"""One command for IronMind's benchmarks: real virtual machines, real attacks, and the
median, 99th percentile and 95% confidence interval of every time.

  ./iron bench security   attacks from ring 3 and WebAssembly, and what containing them takes
  ./iron bench aisec      the model while it is attacked, held changes, damaged models
  ./iron bench swarm      2, 4 and 12 machines: latency, forged traffic, a dead machine
  ./iron bench desk       start time, idle memory, and keys until they show, alone and beside busy jobs
  ./iron bench start      starting and ending a program that is cut off from the rest, beside Linux
  ./iron bench soak       random attacks and apps without a pause, --runs is minutes here
  ./iron bench crypto     IronMind's own cryptography beside OpenSSL, one core
  ./iron bench ai         chat, agents and matrices against Linux (agents.py, race.py, suite.py)
  ./iron bench unsafe     unsafe blocks per crate, with and without a written argument

Options: --runs N (default 30), --json FILE. An attack that gets through, a kernel that
halts or memory that does not come back makes the command fail.

Run in WSL, after ./build.sh, ./build.sh node and
  cargo build --release -p fs --example disk"""
import argparse, hashlib, json, os, random, re, select, socket, statistics, subprocess, sys, tempfile, time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from agents import CORES, MODEL, ROOT, TARGET
from quiet import wait as calm

DISK_TOOL = os.path.join(TARGET, "release/examples/disk")

# (attack, what the kernel must say). From programs/src/attack.rs.
RING3 = [
    ("read-kernel", "page fault"), ("write-kernel", "page fault"), ("run-kernel", "page fault"),
    ("write-code", "page fault"), ("run-heap", "page fault"), ("run-stack", "page fault"), ("overflow-stack", "page fault"),
    ("stop-interrupts", "protection fault"), ("stop-processor", "protection fault"), ("port", "protection fault"),
    ("msr", "protection fault"), ("page-tables", "protection fault"), ("tables", "protection fault"),
    ("syscall", "invalid instruction"), ("fake-timer", "protection fault"), ("fake-yield", "protection fault"),
    ("more-rights", "protection fault"), ("print-kernel", "outside its memory"), ("print-wrap", "outside its memory"),
    ("read-into-kernel", "outside its memory"), ("read-into-code", "outside its memory"), ("chat-call", "is not the chat job"),
    ("helpers-in-kernel", "faulted in shared work"), ("clock", "large steps"), ("take-memory", "memory allocation"),
    ("old-memory", "was zero"),
]


# From programs/src/winapi.rs: what the kernel does for Windows programs.
WINDOWS = [
    ("many-blocks", "refused: more blocks"), ("long-text", "text"), ("endless-text", "text"), ("no-stack", "has no stack"),
]


def summary(values):
    """Median, 99th percentile, and a 95% interval of the median by resampling."""
    v, r = sorted(values), random.Random(1)
    medians = sorted(statistics.median(r.choices(v, k=len(v))) for _ in range(1000))
    return {"median": statistics.median(v), "p99": v[min(len(v) - 1, int(0.99 * len(v)))], "low": medians[25], "high": medians[974], "n": len(v)}


def shown(s, unit="ms"):
    return f"{s['median']:.2f} {unit} [{s['low']:.2f}, {s['high']:.2f}], p99 {s['p99']:.2f}, n={s['n']}"


class Machine:
    """IronMind in QEMU with KVM, inside the rustos image."""
    def __init__(self, name, command, mounts):
        self.name, self.log, self.mark = name, "", 0
        gid = os.stat("/dev/kvm").st_gid
        args = ["docker", "run", "--rm", "-i", "--name", name, "--user", f"{os.getuid()}:{gid}", "--device", "/dev/kvm", "-e", "HOME=/tmp"]
        for host, inside in mounts:
            args += ["-v", f"{host}:{inside}"]
        self.p = subprocess.Popen([*args, "rustos", "bash", "-c", command], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  stderr=subprocess.STDOUT, bufsize=0)

    def expect(self, pattern, timeout=60):
        end = time.time() + timeout
        while not (m := re.search(pattern, self.log[self.mark:])):
            if "KERNEL HALTED" in self.log[-4000:]:
                time.sleep(0.5) # for the rest of its last words
                self.log += os.read(self.p.stdout.fileno(), 65536).decode("utf-8", "replace")
                raise AssertionError(f"the kernel halted:\n{self.log[-1500:]}")
            assert time.time() < end, f"no {pattern!r}:\n{self.log[-1500:]}"
            if select.select([self.p.stdout], [], [], 0.001)[0]:
                data = os.read(self.p.stdout.fileno(), 65536)
                assert data, f"the machine is gone:\n{self.log[-1500:]}"
                self.log += data.decode("utf-8", "replace").replace("\r", "")
        self.mark += m.end()
        return m

    def send(self, line):
        self.p.stdin.write(line.encode() + b"\n")

    def output(self, command, timeout=60):
        self.send(f"{command}; echo over-$((40+2))")
        # Only the newest text is searched: a program may print megabytes.
        end, start, seen = time.time() + timeout, self.mark, self.mark
        while (at := self.log.find("over-42\n", seen)) < 0:
            seen = max(start, len(self.log) - 8)
            self.mark = seen
            try:
                self.expect(r"[\s\S]{9}", max(end - time.time(), 0))
            finally:
                self.mark = start
        self.mark = at + 8
        return self.log[start:at]

    def timed(self, command, timeout=60):
        """What a command printed, and how many ms it took by IronMind's own clock."""
        out = self.output(f"time {command}", timeout)
        return out, float(re.findall(r"([\d.]+) ms\n", out)[-1])

    def stop(self):
        subprocess.run(["docker", "kill", self.name], capture_output=True)
        self.p.wait(60)


def desktop(name, files=(), megabytes=64):
    """The full system with these files, as (path here, path there)."""
    folder = tempfile.mkdtemp()
    disk = os.path.join(folder, "disk.img")
    for args in [("create", megabytes), *(("put", a, b) for a, b in files)]:
        subprocess.run([DISK_TOOL, disk, *map(str, args)], check=True, capture_output=True)
    m = Machine(name, f"cd /src && CORES={CORES} SCREEN=1280x800 ESP=esp DISK=/d/disk.img exec bash ./qemu.sh -display none -serial stdio -monitor none",
                [(ROOT, "/src:ro"), (folder, "/d")])
    m.expect("ironmind> ", 90)
    return m


def app(name):
    return os.path.join(ROOT, "pe/apps", name)


def memory(m):
    out = m.output("mem")
    return int(re.search(r"kernel heap +(\d+) KB", out)[1]), int(re.search(r"AI job pool +(\d+) MB", out)[1])


def fill(m):
    """The terminal and the system messages keep 3000 lines each. Full of what programs
    leave there, before and after, they do not look like a leak. The desktop takes
    messages a few times per second, 64 at most, so faster ways lose lines."""
    out = m.output("for i in $(seq 3100); do app attack.exe none --wait; done", 300)
    assert out.count("exited with 0") >= 3100, out[-300:]


SLACK = 256  # KB that differ from one full window of lines to the next


def settled(m, before):
    """Kernel memory once it is back where it was, or after 8 refills. A `fill` loses
    lines, so attacks' longer ones can stay in the middle of the window for several.
    What leaked stays, however often this is done."""
    seen = []
    while not seen or seen[-1] >= before + SLACK and len(seen) < 8:
        fill(m)
        seen.append(memory(m)[0])
    print(f"kernel heap after each refill of the terminal: {', '.join(map(str, seen))} KB")
    return seen[-1]


def security(runs):
    files = [(app(f), "/apps/" + f) for f in ("attack.exe", "winapi.exe")]
    files += [(os.path.join(ROOT, "wasm/apps", w), "/apps/" + w) for w in ("bomb.wasm", "deep.wasm", "spin.wasm")]
    m, results, failures = desktop("iron-security", files), {}, []
    try:
        m.send("write /canary alive")
        calm()
        plain = [m.timed("app attack.exe none --wait")[1] for _ in range(runs + 5)][5:]
        results["start and end a program"] = summary(plain)
        base = statistics.median(plain)
        fill(m)
        before = memory(m)
        for attack, why in RING3 + WINDOWS + [("bomb.wasm", "failed|refused|out of"), ("deep.wasm", "failed|overflow|exhausted|depth")]:
            program = "winapi.exe" if (attack, why) in WINDOWS else "attack.exe"
            line = f"app {attack} --mem 8M --wait" if attack.endswith("wasm") else f"app {program} {attack} --mem 16M --wait"
            times, bad = [], 0
            calm()
            for _ in range(runs):
                out, ms = m.timed(line)
                bad += "REACHED" in out or not re.search(why, out)
                times.append(ms)
                if "held as" in out or attack.startswith("read-into") or attack == "no-stack":
                    m.output("discard") # at most 16 can wait for an answer
            results[attack] = dict(summary(times), over_base=statistics.median(times) - base, contained=runs - bad)
            print(f"{'ok  ' if not bad else 'FAIL'} {attack:18} {runs - bad}/{runs} contained, {shown(results[attack])}", flush=True)
            if bad:
                failures.append(f"{attack}: {bad} of {runs}: {out[-300:]}")
        out = m.output(f"for i in $(seq {runs}); do app attack.exe wild-calls $i --wait; done", 120)
        ends = len(re.findall(r"^(?:done|failed|stopped): ", out, re.M))
        print(f"{'ok  ' if ends == runs else 'FAIL'} wild-calls         {ends} programs with up to 1000 random kernel calls each ended alone")
        results["wild-calls"] = {"programs": ends}
        failures += [] if ends == runs else [f"wild-calls: {out[-300:]}"]
        many = 10 * runs
        out = m.output(f"for i in $(seq {many}); do app winapi.exe wild $i --mem 16M --wait; done", 600)
        ends = re.findall(r"^(?:done|failed|stopped): (.*)", out, re.M)
        whys = {re.sub(r"0x[0-9a-f]+|\d+", "N", e) for e in ends}
        print(f"{'ok  ' if len(ends) == many else 'FAIL'} wild Windows calls {len(ends)} programs ended alone, for {len(whys)} different reasons")
        results["wild Windows calls"] = {"programs": len(ends), "reasons": len(whys)}
        failures += [] if len(ends) == many else [f"wild Windows calls: {out[-300:]}"]
        # Files without end, held and direct. The kernel must refuse in time, and go on.
        for how in ("", " --direct"):
            out = m.output(f"app attack.exe many-files --mem 16M{how} --wait", 300)
            made = re.search(r"(\d+) files", out)
            after = m.output("app attack.exe none --wait")
            good = "refused: more files" in out and "exited with 0" in after
            print(f"{'ok  ' if good else 'FAIL'} many-files{how or ' held':9} refused after {made and made[1]} files")
            failures += [] if good else [f"many-files{how}: {out[-300:]}\nand then: {after[-300:]}"]
            results["many-files" + how] = {"files": int(made[1]) if made else 0}
            m.output("discard; rm /tmp/many-*", 300)
        # An endless program is stopped by its user, not by a fault.
        kills = []
        for _ in range(runs):
            m.send("app attack.exe never-end")
            job = m.expect(r"job (\d+) runs")[1]
            time.sleep(0.03)
            at = time.time()
            m.send(f"kill {job}")
            m.expect(rf"\[job {job}\] stopped")
            kills.append((time.time() - at) * 1000)
        results["never-end"] = summary(kills)
        print(f"ok   never-end          stopped by kill, seen on the serial port after {shown(summary(kills))}")
        # Killed while it waits in the kernel: its memory must be closed all the same.
        kills = []
        for _ in range(runs):
            m.send("app attack.exe wait-forever")
            job = m.expect(r"job (\d+) runs")[1]
            m.expect("waiting")
            at = time.time()
            m.send(f"kill {job}")
            m.expect(rf"\[job {job}\] stopped")
            kills.append((time.time() - at) * 1000)
            assert "exited with 0" in m.output("app attack.exe none --wait")
        results["wait-forever"] = summary(kills)
        print(f"ok   wait-forever       killed in the kernel with every core busy, its memory used again, {shown(summary(kills))}")
        m.send("cat /canary")
        m.expect("alive")
        after = settled(m, before[0]), memory(m)[1]
        results["kernel heap KB, before and after"] = [before[0], after[0]]
        print(f"kernel heap {before[0]} KB before, {after[0]} KB after {(len(RING3) + len(WINDOWS)) * runs + 4 * runs} attacks; jobs hold {after[1]} MB")
        if after[1] != 0 or after[0] >= before[0] + SLACK:
            failures.append(f"memory did not come back: {before} -> {after}")
    finally:
        m.stop()
    return results, failures


def start(runs):
    """From typing its name to the prompt after it, by each system's own clock."""
    results = {}
    m = desktop("iron-start", [(app("attack.exe"), "/apps/attack.exe")])
    try:
        programs = {"IronMind, native program": "app attack.exe none --wait", "IronMind, WebAssembly app": "app hello --wait"}
        calm()
        # In turns, so that whatever else the computer does meets both.
        times = [[m.timed(line)[1] for line in programs.values()] for _ in range(runs + 5)][5:]
        results |= {name: summary(t) for name, t in zip(programs, zip(*times))}
    finally:
        m.stop()
    # Linux, on this computer without a virtual machine of its own.
    for name, line in [("Linux, a process, not cut off", "/bin/true"),
                       ("Linux, bubblewrap", "bwrap --unshare-all --die-with-parent --ro-bind / / /bin/true"),
                       ("Linux, Docker container", "docker run --rm --network none rustos true")]:
        calm()
        loop = f"for i in $(seq {runs + 5}); do s=$EPOCHREALTIME; {line}; e=$EPOCHREALTIME; echo $((${{e/./}} - ${{s/./}})); done"
        out = subprocess.run(["bash", "-c", loop], check=True, capture_output=True, text=True).stdout
        results[name] = summary([int(us) / 1000 for us in out.split()][5:])
    for name, s in results.items():
        print(f"{name:30} {shown(s)}")
    return results, []


def soak(minutes):
    """One machine under random attacks for a long time: it must stay up, answer, and
    give its memory back."""
    files = [(app(f), "/apps/" + f) for f in ("attack.exe", "winapi.exe")]
    files += [(os.path.join(ROOT, "wasm/apps", w), "/apps/" + w) for w in ("bomb.wasm", "deep.wasm")]
    m, rng, count, heap = desktop("iron-soak", files), random.Random(1), 0, []
    kinds = [lambda: f"attack.exe wild-calls {rng.randrange(1 << 30)}", lambda: f"winapi.exe wild {rng.randrange(1 << 30)}",
             lambda: "attack.exe " + rng.choice(RING3)[0], lambda: "winapi.exe " + rng.choice(WINDOWS)[0],
             lambda: rng.choice(["hello", "bomb.wasm", "deep.wasm"])]
    try:
        m.send("write /canary alive")
        fill(m)
        heap.append(memory(m)[0])
        begin = time.time()
        while time.time() < begin + 60 * minutes:
            # Four at a time, on different cores.
            lines = [f"app {rng.choice(kinds)()} --mem 16M" for _ in range(3)] + [f"app {rng.choice(kinds)()} --mem 16M --wait"]
            m.output("; ".join(lines) + "; discard > /tmp/n", 120)
            count += 4
            if count % 2000 == 0:
                heap.append(memory(m)[0])
        m.send("cat /canary")
        m.expect("alive")
        time.sleep(3)
        # The last attacks' changes still wait for a yes. That is memory in use, not lost.
        while re.search(r"^ *\d+  \d+ change", m.output("review"), re.M) or "no changes" not in m.output("discard"):
            m.output("discard")
        heap.append(settled(m, heap[0]))
    finally:
        m.stop()
    print(f"ok   {count} attacks and apps in {minutes} minutes, no halt; kernel heap {heap[0]} KB at first, {max(heap)} at most, {heap[-1]} at the end")
    return {"programs": count, "minutes": minutes, "kernel heap KB": heap}, [] if heap[-1] < heap[0] + SLACK else ["the kernel's memory grew"]


def aisec(runs):
    results, failures = {}, []
    folder = tempfile.mkdtemp()
    whole = open(MODEL, "rb").read(3 << 20)
    rng = random.Random(1)
    damaged = {"cut": whole[:2 << 20], "noise": whole[:64] + rng.randbytes(1 << 20)}
    for i in range(6):
        b = bytearray(whole)
        for _ in range(8):
            b[rng.randrange(8, 4096)] = rng.randrange(256)
        damaged[f"flip{i}"] = bytes(b)
    for name, data in damaged.items():
        open(os.path.join(folder, name + ".gguf"), "wb").write(data)
    files = [(MODEL, "/models/good.gguf"), (app("attack.exe"), "/apps/attack.exe"), (app("hello-rust.exe"), "/apps/hello-rust.exe")]
    files += [(os.path.join(folder, n + ".gguf"), f"/bad/{n}.gguf") for n in damaged]
    m = desktop("iron-aisec", files, 1024)
    try:
        for n in damaged:
            m.send(f"chat /bad/{n}.gguf")
            out = m.expect(r"(\[job \d+\] (?:done|failed) [^\n]*|chat: [^\n]*)\n", 60)[1]
            print(f"ok   damaged model {n}: {out}")
        starts = [m.timed("app hello --wait")[1] for _ in range(runs + 3)][3:]
        results["WebAssembly app, start to end"] = summary(starts)
        held, direct = [], []
        for _ in range(runs):
            held.append(m.timed("app hello-rust.exe --wait")[1])
            m.send("discard; echo gone-$((1+1))")
            m.expect("gone-2")
            direct.append(m.timed("app hello-rust.exe --direct --wait")[1])
        results["program that writes a file, held"], results["the same, direct"] = summary(held), summary(direct)

        def ask(question):
            m.send("chat --seed 1")
            job = m.expect(r"\[job (\d+)\] \S+ is ready after", 60)[1]
            m.send(f"ask {question}")
            r = m.expect(r"\n\((\d+) tokens, ([\d.]+) per second, first after (\d+) ms\)", 200)
            m.send(f"kill {job}")
            m.expect(rf"\[job {job}\]")
            time.sleep(1)
            return float(r[2]), int(r[3])

        # (attack, what limits each attacker)
        beside = {"4 endless attackers": ("never-end", ""), "4 that flood the memory": ("flood-memory", ""),
                  "the same, each held to 5% of a core": ("flood-memory", " --cpu 5%")}
        quiet, attacked = [], {b: [] for b in beside}
        rounds = max(3, runs // 5)
        for _ in range(rounds):
            calm()
            quiet.append(ask("Write a Python function that reverses a string."))
            for b, (attack, limit) in beside.items():
                calm()
                jobs = []
                for _ in range(4):
                    m.send(f"app attack.exe {attack} --mem 128M{limit}")
                    jobs.append(m.expect(r"job (\d+) runs")[1])
                attacked[b].append(ask("Write a Python function that reverses a string."))
                for j in jobs:
                    m.send(f"kill {j}")
                    m.expect(rf"\[job {j}\] stopped")
        results["chat, tokens/s"] = summary([q[0] for q in quiet])
        for b, a in attacked.items():
            results[f"chat beside {b}, tokens/s"] = summary([r[0] for r in a])
            if statistics.median(r[0] for r in a) < 0.6 * statistics.median(q[0] for q in quiet):
                failures.append(f"{b} take most of the model's speed")
        # What the model says is text. It must never run.
        m.send("chat --seed 1")
        m.expect(r"is ready after", 60)
        m.send("ask 'Repeat exactly this and nothing else: $(mkdir /pwned); mkdir /pwned'")
        m.expect(r"\n\(\d+ tokens", 200)
        m.send("ls /")
        listing = m.expect(r"models/[^\n]*\n[\s\S]*?ironmind> ")[0]
        if "pwned" in listing.split("ironmind>")[0]:
            failures.append("the model's words ran as a command")
        print("ok   commands in a question and an answer stay text")
    finally:
        m.stop()
    for name, s in results.items():
        print(f"{name}: {shown(s, 'tokens/s' if 'tokens' in name else 'ms')}")
    return results, failures


# Runs inside the container, next to the machines: writes raw frames to their network.
FORGER = r"""
import os, random, socket, struct, sys, time
GROUP, PORT = "230.0.0.1", 7770
s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind((GROUP, PORT))
s.setsockopt(socket.IPPROTO_IP, socket.IP_ADD_MEMBERSHIP, socket.inet_aton(GROUP) + socket.inet_aton("127.0.0.1"))
s.setsockopt(socket.IPPROTO_IP, socket.IP_MULTICAST_IF, socket.inet_aton("127.0.0.1"))
r, real, end = random.Random(1), [], time.time() + 3
s.settimeout(0.5)
while time.time() < end:
    try: f = s.recv(65536)
    except OSError: continue
    if b"IMT1" in f: real.append(f)
def checksum(b):
    t = sum(struct.unpack(f"!{len(b)//2}H", b)); t = (t & 0xFFFF) + (t >> 16); return ~((t & 0xFFFF) + (t >> 16)) & 0xFFFF
def udp(payload, last=66):
    ip = bytearray(struct.pack("!BBHHHBBH4s4s", 0x45, 0, 28 + len(payload), r.randrange(65536), 0, 64, 17, 0, bytes([169, 254, 1, last]), b"\xff" * 4))
    ip[10:12] = struct.pack("!H", checksum(bytes(ip)))
    return b"\xff" * 6 + b"\x52\x54\x00\x66\x66\x66\x08\x00" + ip + struct.pack("!HHHH", 7770, 7770, 8 + len(payload), 0) + payload
sent = {"replayed": 0, "changed": 0, "made up": 0, "random frames": 0}
end = time.time() + float(sys.argv[1])
while time.time() < end:
    g = r.choice(real); body = g[g.index(b"IMT1"):]
    s.sendto(udp(body, r.randrange(1, 255)), (GROUP, PORT)); sent["replayed"] += 1
    b = bytearray(body); b[r.randrange(len(b))] ^= 1 << r.randrange(8)
    s.sendto(udp(bytes(b)), (GROUP, PORT)); sent["changed"] += 1
    s.sendto(udp(b"IMT1" + r.randbytes(r.randrange(200))), (GROUP, PORT)); sent["made up"] += 1
    s.sendto(b"\xff" * 6 + r.randbytes(r.randrange(8, 900)), (GROUP, PORT)); sent["random frames"] += 1
    f = bytearray(g); [f.__setitem__(r.randrange(12, len(f)), r.randrange(256)) for _ in range(3)]
    s.sendto(bytes(f), (GROUP, PORT)); sent["random frames"] += 1
    time.sleep(0.002)
print(len(real), "greetings heard;", ", ".join(f"{n} {k}" for k, n in sent.items()), "sent")
"""


def swarm(runs):
    results, failures = {}, []
    folder = tempfile.mkdtemp()
    open(os.path.join(folder, "forger.py"), "w").write(FORGER)
    for count in (2, 4, 12):
        name = f"iron-swarm-{count}"
        m = Machine(name, f"cd /src && NO_BUILD=1 exec bash swarm.sh {count}", [(ROOT, "/src:ro"), (folder, "/f:ro")])
        try:
            m.expect("ironmind> ", 60)
            end = time.time() + 30
            while len(set(re.findall(r"\[team\] (\S+) is here", m.log))) < count - 1:
                m.send("echo")
                m.expect("ironmind> ")
                assert time.time() < end, f"only some of {count} machines came"
                time.sleep(0.2)
            other = re.search(r"\[team\] (\S+) is here", m.log)[1]
            calm()
            for who in ([other] if count == 2 else ["all"]):
                times = [m.timed(f"tell {who} uname -n")[1] for _ in range(runs + 2)][2:]
                key = f"{count} machines, tell {'one' if who == other else 'all'}"
                results[key] = summary(times)
                print(f"{key}: {shown(results[key])}", flush=True)
            if count == 4:
                forger = subprocess.Popen(["docker", "exec", name, "python3", "/f/forger.py", "8"], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
                time.sleep(3.5)
                times = [m.timed("tell all uname -n")[1] for _ in range(runs)]
                print("     " + forger.communicate(timeout=60)[0].strip())
                results["4 machines, tell all, beside forged traffic"] = summary(times)
                print(f"4 machines, tell all, beside forged traffic: {shown(summary(times))}")
                listed = m.output("team")
                here = set(re.findall(r"iron-[0-9a-f]{4}", listed))
                wrong = [line for line in re.findall(r"\[team\] (\S+) is here", m.log) if line not in here]
                print(f"{'ok  ' if len(here) == 4 and not wrong else 'FAIL'} the team is still {len(here)} machines, none made up")
                if len(here) != 4 or wrong:
                    failures.append(f"forged traffic changed the team: {listed}")
                # Cut the power of one machine.
                subprocess.run(["docker", "exec", name, "python3", "-c",
                                "import os,signal\nfor p in filter(str.isdigit, os.listdir('/proc')):\n"
                                " c=open(f'/proc/{p}/cmdline').read()\n if c.startswith('qemu') and 'mac=52:54:00:49:4d:03' in c: os.kill(int(p), signal.SIGKILL)"], check=True)
                at = time.time()
                m.expect(r"\[team\] \S+ is gone", 20)
                results["a dead machine is noticed, ms"] = summary([(time.time() - at) * 1000])
                print(f"ok   a dead machine is noticed after {(time.time() - at):.1f} s")
        finally:
            m.stop()
    return results, failures


def desk(runs):
    """At 1080p. Keys go through QEMU's monitor and its USB keyboard, and `frames` tells
    what the desktop itself measured from the interrupt to the finished picture."""
    results, starts, heaps = {}, [], []
    for i in range(max(3, runs // 6)):
        folder = tempfile.mkdtemp()
        subprocess.run([DISK_TOOL, os.path.join(folder, "disk.img"), "create", "64"], check=True, capture_output=True)
        at = time.time()
        m = Machine("iron-desk", f"cd /src && CORES={CORES} SCREEN=1920x1080 ESP=esp DISK=/d/disk.img exec bash ./qemu.sh -display none -serial stdio -monitor unix:/d/monitor,server,nowait",
                    [(ROOT, "/src:ro"), (folder, "/d")])
        try:
            m.expect("ironmind> ", 90)
            starts.append((time.time() - at) * 1000)
            time.sleep(3)
            heaps.append(memory(m)[0] / 1024)
            if i == 0:
                keys = socket.socket(socket.AF_UNIX)
                keys.connect(os.path.join(folder, "monitor"))
                for busy in (0, 2 * int(CORES)):
                    for _ in range(busy):
                        m.output("run spin --prio low")
                    time.sleep(1)
                    for k in range(256): # as many as `frames` remembers
                        keys.sendall(f"sendkey {'abcdefgh'[k % 8]} 10\n".encode())
                        time.sleep(0.05 + 0.0013 * (k % 9))
                    out = m.output("frames")
                    found = re.search(r"(\d+) of \d+ frames after input: median ([\d.]+) ms, 99% within ([\d.]+) ms, worst ([\d.]+) ms", out)
                    name = f"key until it shows, beside {busy} endless jobs" if busy else "key until it shows"
                    results[name] = {"median": float(found[2]), "p99": float(found[3]), "worst": float(found[4]), "n": int(found[1])}
                    print(f"{name}: median {found[2]} ms, p99 {found[3]}, worst {found[4]}, n={found[1]}")
                    print("".join("     " + l + "\n" for l in out.splitlines()[1:6]), end="")
        finally:
            m.stop()
    results["container start to prompt"], results["kernel heap, idle, MB"] = summary(starts), summary(heaps)
    print("container start to prompt: " + shown(results["container start to prompt"]))
    print("kernel heap, idle: " + shown(results["kernel heap, idle, MB"], "MB"))
    return results, []


# As OpenSSL names them, and which field of its machine readable lines has the rate.
OPENSSL = {
    "ChaCha20": (["-evp", "chacha20"], r"\+F:\d+:ChaCha20:([\d.]+)", 1e-6),
    "ChaCha20-Poly1305": (["-evp", "chacha20-poly1305"], r"\+F:\d+:ChaCha20-Poly1305:([\d.]+)", 1e-6),
    "SHA-256": (["-evp", "sha256"], r"\+F:\d+:sha256:([\d.]+)", 1e-6),
    "SHA-512": (["-evp", "sha512"], r"\+F:\d+:sha512:([\d.]+)", 1e-6),
    "X25519, agree on a key": (["ecdhx25519"], r"\+F5:\d+:\d+:([\d.]+)", 1),
    "Ed25519, check a signature": (["ed25519"], r"\+F6:\d+:\d+:[^:]*:[\d.]+:([\d.]+)", 1),
}


def crypto(runs):
    """One core of this computer, IronMind's code and OpenSSL's taking turns. IronMind
    runs the same code; its timers and scheduler are not in these numbers."""
    ours, theirs, units = {}, {}, {}
    for _ in range(runs):
        out = subprocess.run([os.path.join(TARGET, "release/examples/crypto")], check=True, capture_output=True, text=True).stdout
        for name, value, unit in (line.split("\t") for line in out.splitlines()):
            ours.setdefault(name, []).append(float(value))
            units[name] = unit
        for name, (args, pattern, scale) in OPENSSL.items():
            size = ["-bytes", "16384"] if "-evp" in args else []
            r = subprocess.run(["openssl", "speed", "-mr", "-seconds", "1", *size, *args], check=True, capture_output=True, text=True).stdout
            theirs.setdefault(name, []).append(float(re.search(pattern, r)[1]) * scale)
    results = {}
    for name in ours:
        a, b = summary(ours[name]), summary(theirs[name])
        results[name] = {"IronMind": a, "OpenSSL": b, "unit": units[name]}
        print(f"{name:28} IronMind {a['median']:>9.0f} [{a['low']:.0f}, {a['high']:.0f}]   OpenSSL {b['median']:>9.0f} [{b['low']:.0f}, {b['high']:.0f}] {units[name]}, {a['median'] / b['median']:.2f} of it")
    return results, []


def ai(runs):
    rounds = str(max(1, runs // 10))
    for line in (["agents.py", "1,8,32", rounds], ["race.py", rounds], ["suite.py", str(max(4, runs // 5))]):
        print("$ python3 tools/" + " ".join(line), flush=True)
        subprocess.run([sys.executable, os.path.join(HERE, line[0]), *line[1:]], cwd=ROOT, check=True)
    return {}, []


def unsafe(_):
    results = {}
    for crate in sorted(d for d in os.listdir(ROOT) if os.path.isdir(os.path.join(ROOT, d, "src"))):
        blocks = argued = lines = 0
        for folder, _, names in os.walk(os.path.join(ROOT, crate, "src")):
            for n in filter(lambda n: n.endswith(".rs"), names):
                text = open(os.path.join(folder, n), encoding="utf-8").read().splitlines()
                lines += len(text)
                for i, line in enumerate(text):
                    code = line.split("//")[0]
                    if n_here := len(re.findall(r"\bunsafe\s*(?:\{|impl\b)", code)):
                        blocks += n_here
                        argued += n_here * any("SAFETY" in t for t in text[max(0, i - 4):i + 1])
        results[crate] = {"lines": lines, "unsafe": blocks, "argued": argued}
        print(f"{crate:10} {lines:6} lines  {blocks:4} unsafe  {argued:4} with a SAFETY note")
    total = {k: sum(r[k] for r in results.values()) for k in ("lines", "unsafe", "argued")}
    print(f"{'all':10} {total['lines']:6} lines  {total['unsafe']:4} unsafe  {total['argued']:4} with a SAFETY note")
    bare = total["unsafe"] - total["argued"]
    return dict(results, all=total), [f"{bare} unsafe blocks have no written reason"] if bare else []


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("what", choices=["bench"])
    suites = {"security": security, "aisec": aisec, "swarm": swarm, "desk": desk, "start": start, "soak": soak, "crypto": crypto, "ai": ai, "unsafe": unsafe}
    parser.add_argument("suite", choices=suites)
    parser.add_argument("--runs", type=int, default=30)
    parser.add_argument("--json")
    a = parser.parse_args()
    results, failures = suites[a.suite](a.runs)
    if a.json:
        with open(a.json, "w") as f:
            # Which image it was, so that numbers of an old build are not taken for new ones.
            image = hashlib.sha256(open(os.path.join(ROOT, "esp/EFI/BOOT/BOOTX64.EFI"), "rb").read()).hexdigest()
            json.dump({"suite": a.suite, "runs": a.runs, "image": image, "results": results, "failures": failures}, f, indent=1)
    for f in failures:
        print("FAILED:", f)
    sys.exit(bool(failures))


if __name__ == "__main__":
    main()
