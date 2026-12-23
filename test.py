#!/usr/bin/env python3
"""Boot IronMind in QEMU and test it: the shell over the serial port, the desktop
with simulated mouse and keyboard input, and the disk across restarts and power
cuts. Uses its own temporary disks. Saves screenshots in screenshots/.

Set MODEL to a chat model (Qwen2.5 in GGUF format) to also test chatting. This is
slow without KVM. "test.py chat" tests only that, "test.py music"
only the sound."""
import codecs
import hashlib, os, random, re, selectors, shutil, signal, socket, subprocess, sys, tempfile, threading, time, zlib
from concurrent.futures import ThreadPoolExecutor
from struct import pack, unpack

HERE = os.path.dirname(os.path.abspath(__file__))


class Viewer:
    """A minimal VNC client that only moves the mouse, like the browser demo."""
    def __init__(self, path):
        self.s = socket.socket(socket.AF_UNIX)
        self.s.connect(path)
        self.s.sendall(self.get(12))           # the same protocol version
        assert 1 in self.get(self.get(1)[0])   # access without a password
        self.s.sendall(b"\1")
        assert self.get(4) == bytes(4)
        self.s.sendall(b"\1")
        self.get(20)
        self.get(unpack(">I", self.get(4))[0])  # the machine's name
        # Positions only count once the screen is being shown, so ask for pictures.
        self.s.sendall(pack(">BBHi", 2, 0, 1, 0))  # uncompressed
        threading.Thread(target=self.watch, daemon=True).start()
        self.s.sendall(pack(">BBHHHH", 3, 0, 0, 0, 1280, 800))
        time.sleep(1)

    def watch(self):
        """Throw away the pictures."""
        try:
            while self.s.recv(1 << 20):
                pass
        except OSError:
            pass

    def get(self, n):
        data = b""
        while len(data) < n:
            part = self.s.recv(n - len(data))
            assert part, "VNC connection lost"
            data += part
        return data

    def mouse(self, x, y, down):
        self.s.sendall(pack(">BBHH", 5, int(down), x, y))


class Machine:
    def __init__(self, disk, *extra):
        """With "-machine vmport=off" the mouse reports movements, not positions."""
        self.exact = not extra
        self.viewer, self.down = None, False
        self.monitor_path = os.path.join(tempfile.mkdtemp(), "monitor")
        # The clicks below aim at a screen of 1280 x 800.
        env = dict(os.environ, DISK=disk, SCREEN="1280x800", MONITOR=f"unix:{self.monitor_path},server,nowait")
        self.p = subprocess.Popen(["bash", "run.sh", "-display", "none", "-vnc", f"unix:{self.monitor_path}.vnc", *extra], cwd=HERE, env=env,
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0)
        self.sel = selectors.DefaultSelector()
        self.sel.register(self.p.stdout, selectors.EVENT_READ)
        self.log, self.mark = "", 0

    def expect(self, pattern, timeout=60):
        """Wait for new output matching pattern, and consume up to its end."""
        end = time.time() + timeout
        while True:
            m = re.search(pattern, self.log[self.mark:])
            if m:
                self.mark += m.end()
                return m
            if "KERNEL HALTED" in self.log:
                raise AssertionError(f"no match for {pattern!r}, the kernel halted:\n{self.log[-2500:]}")
            if time.time() > end:
                raise AssertionError(f"no match for {pattern!r}\n{self.diagnose()}")
            if self.sel.select(0.2):
                data = os.read(self.p.stdout.fileno(), 65536)
                if not data:
                    raise AssertionError(f"QEMU exited before {pattern!r}")
                self.log += self.utf8.decode(data).replace("\r", "")

    # Arabic and other text can be cut between two reads.
    utf8 = codecs.getincrementaldecoder("utf-8")("replace")

    def diagnose(self):
        """What the machine does, for a step that timed out."""
        notes = []
        try:
            self.monitor("cpu 0")
            for _ in range(3):
                regs = self.monitor("info registers")
                notes += [l.strip() for l in regs.splitlines() if "RIP=" in l or l.startswith("RSP=")]
                time.sleep(0.5)
        except Exception as e:
            notes.append(f"monitor: {e}")
        # Interrupts are on when RFL has bit 9 (0x200) set.
        before = len(self.log)
        for command in ("ps", "mem"):
            self.send(command)
        stop = time.time() + 8
        while time.time() < stop:
            if self.sel.select(0.2):
                data = os.read(self.p.stdout.fileno(), 65536)
                if not data:
                    break
                self.log += self.utf8.decode(data).replace("\r", "")
        notes.append("--- ps and mem ---")
        notes.append(self.log[before:] or "(no answer)")
        return "\n".join(notes)

    def send(self, line):
        self.p.stdin.write(line.encode() + b"\n")

    def stop(self):
        """Cut the power: end QEMU without any warning."""
        subprocess.run(["pkill", "-KILL", "-P", str(self.p.pid), "qemu-system"])
        self.p.wait(30)

    def monitor(self, command):
        """Run a QEMU monitor command and wait until it is done."""
        if not hasattr(self, "sock"):
            self.sock = socket.socket(socket.AF_UNIX)
            self.sock.connect(self.monitor_path)
            self._prompt()
        self.sock.sendall(command.encode() + b"\n")
        return self._prompt()

    def _prompt(self):
        data = b""
        while not data.endswith(b"(qemu) "):
            data += self.sock.recv(4096)
        return data.decode("ascii", "replace")

    def type(self, text):
        names = {" ": "spc", "\n": "ret", "-": "minus", ".": "dot", "/": "slash", "?": "shift-slash",
                 "*": "shift-8", "(": "shift-9", ")": "shift-0", "+": "shift-equal"}
        for c in text:
            self.monitor("sendkey " + names.get(c, c) + " 20")
            time.sleep(0.06)

    def move(self, x, y):
        """Move the pointer to (x, y). It starts in the middle of the screen."""
        if self.exact:
            self.viewer = self.viewer or Viewer(self.monitor_path + ".vnc")
            self.viewer.mouse(x, y, self.down)
            self.pointer = (x, y)
            return time.sleep(0.2)
        while (x, y) != self.pointer:
            px, py = self.pointer
            dx, dy = (max(-100, min(100, d)) for d in (x - px, y - py))
            self.monitor(f"mouse_move {dx} {dy}")
            self.pointer = (px + dx, py + dy)
            time.sleep(0.05)

    def button(self, down):
        self.down = down
        if self.exact:
            self.viewer.mouse(*self.pointer, down)
        else:
            self.monitor(f"mouse_button {int(down)}")
        time.sleep(0.3)

    def click(self, x, y):
        self.move(x, y)
        time.sleep(0.2)
        self.button(True)
        self.button(False)

    def screen(self, name):
        """Take a screenshot. Returns a function giving the color at (x, y)."""
        time.sleep(0.6)
        path = self.monitor_path + ".ppm"
        self.monitor(f"screendump {path}")
        with open(path, "rb") as f:
            assert f.readline() == b"P6\n"
            w, h = map(int, f.readline().split())
            f.readline()
            data = f.read()
        self.size = (w, h)
        rows = b"".join(b"\0" + data[y * w * 3:(y + 1) * w * 3] for y in range(h))
        chunk = lambda t, b: pack(">I", len(b)) + t + b + pack(">I", zlib.crc32(t + b))
        os.makedirs(os.path.join(HERE, "screenshots"), exist_ok=True)
        with open(os.path.join(HERE, "screenshots", name + ".png"), "wb") as f:
            f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
                    + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))
        return lambda x, y: data[(y * w + x) * 3:][:3].hex()


ACCENT = "f47b3c"
TEAL = "3cc8b4"
# Icons in the dock, at 1280 x 800. Windows also open at known places.
ICONS = {name: (360 + 64 * i, 755) for i, name in enumerate(
    "Terminal Chat Files Editor Monitor Lab Bench Music Calculator Clock System".split())}


def in_front(at, app):
    """Whether the dock shows the app in front: an orange line under its icon."""
    return at(ICONS[app][0], 788) == ACCENT


def shows(m, name, what, there, timeout=30):
    """Take the screenshot `name` until `there` finds what it looks for."""
    end = time.time() + timeout
    while not there(m.screen(name)):
        assert time.time() < end, what + " was not drawn"
    assert m.size == (1280, 800), m.size


def desktop(m, ok):
    start = time.time()
    shows(m, "1-start", "desktop", lambda at: in_front(at, "Terminal"))
    m.pointer = (640, 400)
    ok(f"desktop appears, {time.time() - start:.0f} s after the prompt")

    m.type("run bench 64\n")
    ok("typing in the terminal window runs a job, "
       + m.expect(r"\[job 1\] done .*: ([\d.]+ GFLOPS)")[1])
    m.send("lsusb")  # qemu.sh plugs in a USB keyboard, and QEMU sends keys to it
    ok("the keys came through the USB keyboard, "
       + m.expect(r"keyboard +([1-9]\d* reports)")[1])

    m.click(*ICONS["Monitor"])
    m.click(258, 392)  # Train
    m.expect(r"\[app 2\] step 250")
    m.monitor("sendkey meta_l 20")  # the launcher: n for Neural Lab
    time.sleep(0.5)
    m.type("n")
    m.screen("2-menu")
    m.type("\n")
    m.expect(r"\[job 2\] done", 120)
    at = m.screen("3-trained")
    red = lambda c: int(c[:2], 16)
    # The middle of the map is inside the circle, the corner outside.
    assert red(at(369, 398)) > red(at(209, 238)) + 40, (at(369, 398), at(209, 238))
    ok("clicking Train trains a network, and Neural Lab draws what it learned")

    m.monitor("sendkey alt-f4 20")
    time.sleep(0.5)
    m.click(600, 392)  # Busy loop
    time.sleep(1)
    m.click(655, 465)  # Stop, on the first row
    m.expect(r"\[job 3\] stopped")
    ok("clicking Stop ends a busy job")

    m.click(*ICONS["Files"])
    m.click(220, 167)  # New file
    m.type("todo.txt\n")
    m.type("buy more ram\nthen rest")
    m.screen("4-editor")
    m.send("cat /todo.txt")
    m.expect(r"cat /todo.txt\n+ironmind> ")  # still empty: not saved yet
    m.monitor("sendkey ctrl-s 20")
    # The desktop saves on its next frame, which can take a moment.
    for _ in range(20):
        m.send("cat /todo.txt")
        if m.expect(r"cat /todo.txt\n+(buy more ram\nthen rest\n)?\n*ironmind> ").group(1):
            break
        time.sleep(0.5)
    else:
        raise AssertionError("the file was not saved")
    ok("a file made in Files and typed in Editor is saved")

    m.move(600, 145)
    m.button(True)
    m.move(700, 245)
    m.button(False)
    at = m.screen("5-windows")
    # The window in front has orange marks at its corners.
    assert at(229, 235) == ACCENT and at(129, 135) != ACCENT, (at(229, 235), at(129, 135))
    m.click(*ICONS["System"])
    ok("windows can be dragged")

    for app, keys in [("Calculator", "12*(3+4)/5"), ("Clock", "")]:
        m.click(*ICONS[app])
        m.type(keys)
        m.screen("6-" + app.lower())
    ok("calculator and clock open, see screenshots/")
    return 3


def notes(path):
    """The melody in a recording: the strongest tone of each piece of time."""
    import array, math
    with open(path, "rb") as f:
        sound = array.array("h", f.read()[44:])[::2]  # one side of stereo
    rate, size, names = 44100, 8820, "C C# D D# E F F# G G# A A# B".split()
    result = []
    for start in range(0, len(sound) - size, size):
        part = sound[start:start + size:4]
        def strength(note):
            turn = 2 * math.pi * 440 * 2 ** ((note - 69) / 12) * 4 / rate
            return math.hypot(sum(v * math.cos(turn * i) for i, v in enumerate(part)),
                              sum(v * math.sin(turn * i) for i, v in enumerate(part)))
        if max(map(abs, part)) < 500:
            continue
        best = max(range(57, 90), key=strength)
        name = names[best % 12] + str(best // 12 - 1)
        if not result or result[-1] != name:
            result.append(name)
    return result


def music(ok, disk):
    """Play a song into a file, then listen to it."""
    path = os.path.join(tempfile.mkdtemp(), "sound.wav")
    os.environ["AUDIO"] = "wav,path=" + path
    m = Machine(disk)
    del os.environ["AUDIO"]
    try:
        m.expect("ironmind> ", 180)
        time.sleep(3)
        m.pointer = (640, 400)
        m.click(*ICONS["Music"])
        m.click(720, 298)  # Minuet in G, in the playlist
        time.sleep(6)
        m.screen("7-music")
        m.click(291, 513)  # pause
        time.sleep(1)
    finally:
        m.stop()
    heard = notes(path)
    assert "D5 G4 A4 B4 C5 D5 G4" in " ".join(heard), heard
    ok(f"the sound card plays the right notes: {' '.join(heard[:12])}")


def apps(ok, disk):
    """WebAssembly apps run as jobs, inside their budget, and can be stopped."""
    for name in ("spin", "bomb", "deep"):
        host(disk, "put", os.path.join(HERE, "wasm", "apps", name + ".wasm"), f"/apps/{name}.wasm")
    m = Machine(disk)
    try:
        m.expect("ironmind> ", 180)
        m.send("app hello")
        n = int(m.expect(r"job (\d+) runs hello")[1])
        m.expect(rf"\[app {n}\] Hello from a WebAssembly app on IronMind!")
        m.expect(rf"\[job {n}\] done hello exited with 0")
        ok("a WebAssembly app prints and exits")
        m.send("app spin.wasm --mem 8M")
        m.expect(rf"job {n + 1} runs spin.wasm")
        time.sleep(2)
        m.send("ps")
        m.expect(rf" {n + 1}  app +running +normal +\d+K/ +8192K")
        m.send("uptime")
        m.expect(r"\d+\.\d{3} s")
        m.send(f"kill {n + 1}")
        m.expect(rf"\[job {n + 1}\] stopped")
        m.send("mem")
        m.expect(r"AI job pool +0 MB used")
        ok("an endless app stays within 8 MB, is stopped, and returns its memory")
        m.send("app nothere.wasm")
        m.expect(rf"\[job {n + 2}\] \w+ /apps/nothere.wasm: no such file")
        ok("a missing app fails cleanly")
        # Attacks on the sandbox: each fails only its own job.
        m.send("app bomb.wasm --mem 8M")
        m.expect(rf"\[job {n + 3}\] \w+ bomb.wasm: .*table")
        m.send("app deep.wasm --mem 8M")
        m.expect(rf"\[job {n + 4}\] \w+ deep.wasm: .*stack")
        m.send("app hello")
        m.expect(rf"\[job {n + 5}\] done hello exited with 0")
        m.send("mem")
        m.expect(r"AI job pool +0 MB used")
        ok("a 160 MB table and endless recursion fail only their own job")
    finally:
        m.stop()


def network(ok, disk):
    """DHCP, TCP and an HTTP download from a server on this computer, which the
    virtual machine reaches at 10.0.2.2."""
    import functools, http.server
    folder = tempfile.mkdtemp()
    data = random.Random(2).randbytes(1_500_000)
    open(os.path.join(folder, "model.bin"), "wb").write(data)
    class Quiet(http.server.SimpleHTTPRequestHandler):
        def log_message(self, *a):
            pass
    handler = functools.partial(Quiet, directory=folder)
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    port = server.server_address[1]
    m = Machine(disk)
    try:
        m.expect("network: virtio card", 180)
        m.expect("ironmind> ", 60)
        m.send("net")
        m.expect(r"address  10\.0\.2\.15/24", 60)
        ok("the network card gets an address by DHCP")
        m.send(f"get http://10.0.2.2:{port}/model.bin /model.bin")
        ms = int(m.expect(r"saved 1500000 bytes to /model.bin in (\d+) ms", 120)[1])
        m.send("sha256sum /model.bin")
        m.expect(hashlib.sha256(data).hexdigest(), 60)
        ok(f"downloads 1.5 MB over TCP in {ms} ms, the same bytes")
        m.send(f"get http://10.0.2.2:{port}/missing")
        m.expect("no such file", 60)
        ok("a missing file is an error")
    finally:
        m.stop()
        server.shutdown()


class Swarm(Machine):
    """Machines from swarm.sh. This talks to the first one."""
    def __init__(self, net, first, count, key, *desktop, **env):
        self.monitor_path = os.path.join(tempfile.mkdtemp(), "monitor")
        env = dict(os.environ, NO_BUILD="1", TEAM_NET=net, FIRST=str(first), KEY=key, SCREEN="1280x800",
                   MONITOR=f"unix:{self.monitor_path},server,nowait", **env)
        self.p = subprocess.Popen(["bash", "swarm.sh", str(count), *desktop], cwd=HERE, env=env,
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0, start_new_session=True)
        self.sel = selectors.DefaultSelector()
        self.sel.register(self.p.stdout, selectors.EVENT_READ)
        self.log, self.mark = "", 0

    def diagnose(self):
        return self.log[-3000:]

    def stop(self):
        # The script and all its machines.
        if self.p.poll() is None:
            os.killpg(self.p.pid, signal.SIGTERM)
        self.p.wait(30)

    def ask(self, command, pattern, timeout=30):
        """Run a command, and return its output once it matches and the prompt is back."""
        start = time.time()
        self.send(command)
        self.expect(re.escape(command.split()[-1]) + r"\n", timeout)  # the echo
        got = self.expect(rf"([\s\S]*?{pattern}[\s\S]*?)ironmind> ", timeout)
        self.took = time.time() - start
        return got[1]


def team(ok, model=None):
    """Several machines on one network, without DHCP, work together."""
    for kind in (["node"], []):
        subprocess.run(["bash", "build.sh", *kind], cwd=HERE, check=True, stdout=subprocess.DEVNULL)
    with ThreadPoolExecutor() as pool:
        for part in [pool.submit(team_of_nodes, ok), pool.submit(team_with_desktop, ok, model)]:
            part.result()


def team_of_nodes(ok):
    """Light machines find each other and share work. One with another key stays out."""
    net, key = f"230.0.0.1:{random.randrange(20000, 40000)}", os.urandom(16).hex()
    m = Swarm(net, 1, 3, key)
    stranger = Swarm(net, 40, 1, "f" * 32)
    try:
        for _ in range(2):
            m.expect(r"\[team\] iron-4d0[23] is here", 120)
        used = int(re.search(r"(\d+) KB used", m.ask("mem", "KB used"))[1])
        ok(f"three machines with 128 MB and no disk find each other without DHCP, their kernels use {used / 1024:.1f} MB")
        out = m.ask("tell iron-4d02 'whoami; pwd; hostname; echo $((6 * 7))'", "42")
        assert out.split() == ["guest", "/", "iron-4d02", "42"], out
        took = m.took
        out = m.ask("tell all uname -n | sort", "4d03: iron-4d03")
        assert out.split("\n")[:2] == ["iron-4d02: iron-4d02", "iron-4d03: iron-4d03"], out
        ok(f"a command on another machine answers in {took * 1000:.0f} ms, and on all in {m.took * 1000:.0f} ms, as guest")
        out = m.ask("tell all 'cd /tmp; x=1'; tell all 'pwd; echo x=$x'", "4d03: x=")
        assert out.count(": /\n") == 2 and out.count(": x=\n") == 2, out
        for command in ("reboot", "su", "team leave", "tell any ls", "format --erase"):
            m.ask(f"tell iron-4d02 {command}", "only at the machine itself")
        ok("a caller leaves nothing for the next, and cannot switch off or take over a machine")
        # One after the other, each to the machine that has the most time.
        out = m.ask("tell any hostname; tell any hostname", "iron-4d0[23]\niron-4d0[23]")
        assert len(set(out.split())) == 2, out
        out = m.ask("tell all run train --mem 8M --wait", r"4d03: done: [^\n]*", 120)
        assert len(re.findall(r"done: loss [\d.]+, 25\d/256 correct", out)) == 2, out
        ok(f"two machines train a network at the same time for a third, in {m.took:.1f} s")
        out = m.ask("tell iron-4d02 'seq 1 20000' | sha256sum", "[0-9a-f]{64}")
        assert hashlib.sha256("".join(f"{i}\n" for i in range(1, 20001)).encode()).hexdigest() in out, out
        ok(f"109 KB of output arrive complete, in {m.took:.1f} s")
        stranger.expect("this machine is iron-4d28", 60)
        out = m.ask("team", "iron-4d03")
        assert "4d28" not in out, out
        stranger.ask("tell any hostname", "no other machine of the team is here")
        ok("a machine with another key sees nobody, and nobody sees it")
    finally:
        m.stop()
        stranger.stop()


def team_with_desktop(ok, model):
    """The full desktop joins two light machines, answers their questions, and dies."""
    net, key = f"230.0.0.1:{random.randrange(40000, 60000)}", os.urandom(16).hex()
    folder = tempfile.mkdtemp()
    disk = os.path.join(folder, "disk.img")
    host(disk, "create", os.path.getsize(model) * 3 // 2 >> 20 if model else 64)
    if model:
        host(disk, "put", model, "/models/test.gguf")
    m = Swarm(net, 1, 2, key)
    d = Swarm(net, 9, 1, key, "desktop", "-display", "none", DISK=disk)
    try:
        for _ in range(2):
            d.expect(r"\[team\] iron-4d0[12] is here", 120)
        d.ask("tell all run spin --mem 1M", "4d02: [^(]")  # so that there is something to see
        shows(d, "14-team", "desktop", lambda at: in_front(at, "Terminal"))
        d.monitor("sendkey alt-f4 20")  # the terminal hides the team
        # A light for each of the three machines, and none for a fourth.
        lights = lambda at: [at(62, 286 + 26 * i) in (ACCENT, TEAL) for i in range(4)]
        shows(d, "14-team", "team", lambda at: lights(at) == [True, True, True, False])
        ok("a desktop joins and shows the team, see screenshots/14-team.png")
        if model:
            m.ask("ask hello", "no model")
            d.send("chat /models/test.gguf")
            d.expect("is ready after", 400)
            time.sleep(2)  # until the others heard of it
            out = m.ask("ask What is the capital of France? One word.", r"tokens, [\d.]+ per second", 300)
            assert "(iron-4d09 answers)" in out and "Paris" in out, out
            ok("a machine without a model has its question answered by the one that has it")
        d.stop()
        m.expect(r"\[team\] iron-4d09 is gone", 30)
        m.ask("tell iron-4d09 hostname", "no such machine")
        ok("a machine that dies is forgotten")
    finally:
        d.stop()
        m.stop()
        shutil.rmtree(folder)


def windows(ok, disk):
    """Windows console programs run in user mode and cannot reach the kernel."""
    hello = open(os.path.join(HERE, "pe", "apps", "hello.exe"), "rb").read()
    folder = tempfile.mkdtemp()
    # The same program with its first instructions replaced: one reads kernel
    # memory (mov rax, [0x100000]), one tries to stop the processor (cli; hlt).
    for name, code in [("peek.exe", b"\x48\xA1" + pack("<Q", 0x100000)), ("halt.exe", b"\xFA\xF4")]:
        bad = bytearray(hello)
        bad[0x200:0x200 + len(code)] = code
        open(os.path.join(folder, name), "wb").write(bad)
    host(disk, "put", os.path.join(HERE, "pe", "apps", "hello.exe"), "/apps/hello.exe")
    host(disk, "put", os.path.join(folder, "peek.exe"), "/apps/peek.exe")
    host(disk, "put", os.path.join(folder, "halt.exe"), "/apps/halt.exe")
    host(disk, "put", os.path.join(HERE, "pe", "apps", "hello-rust.exe"), "/apps/hello-rust.exe")
    host(disk, "put", os.path.join(HERE, "pe", "apps", "winapi.exe"), "/apps/winapi.exe")
    for crt in ("crt-md.exe", "crt-mt.exe"):
        host(disk, "put", os.path.join(HERE, "pe", "apps", crt), "/apps/" + crt)
    m = Machine(disk)
    try:
        m.expect("ironmind> ", 180)
        m.send("app hello.exe")
        n = int(m.expect(r"job (\d+) runs hello.exe")[1])
        m.expect(rf"\[app {n}\] Hello from a Windows program on IronMind!")
        m.expect(rf"\[job {n}\] done hello.exe exited with 0")
        ok("a Windows program prints and exits")
        m.send("app peek.exe")
        m.expect(rf"\[job {n + 1}\] failed page fault")
        m.send("app halt.exe")
        m.expect(rf"\[job {n + 2}\] failed protection fault")
        m.send("app hello.exe")
        m.expect(rf"\[job {n + 3}\] done hello.exe exited with 0")
        m.send("mem")
        m.expect(r"AI job pool +0 MB used")
        ok("programs that touch the kernel are stopped, and the system goes on")
        m.send("app hello-rust.exe")
        m.expect(rf"\[app {n + 4}\] Hello from a Rust program on IronMind!")
        m.expect(rf"\[app {n + 4}\] saved and read back \d+ bytes")
        m.expect(rf"\[job {n + 4}\] done hello-rust.exe exited with 0")
        m.send("cat /rust-hello.txt")
        m.expect("written by a program in user mode")
        ok("a Rust program prints, keeps time and saves a file through system calls")
        m.send("app winapi.exe")
        m.expect(rf"\[app {n + 5}\] TLS, heap, virtual memory and files work")
        m.expect(rf"\[job {n + 5}\] done winapi.exe exited with 0")
        m.send("cat /winapi.txt")
        m.expect("files from a Windows program")
        ok("a Windows program uses thread-local storage, its heap, virtual memory and files")
        # A C program as MSVC builds it, with the C runtime in DLLs and inside it.
        for k, crt in enumerate(("crt-md.exe", "crt-mt.exe")):
            j = n + 6 + k
            m.send("rm -f /crt.txt")
            m.send("app " + crt)
            m.expect(rf"\[app {j}\] hello from C: 1 argument\(s\), first \S*crt-m")
            m.expect(rf"\[app {j}\] numbers -42 7 3000000000 ff FF 00042 7   \| -1 1099511627776 4 A text %")
            m.expect(rf"\[app {j}\] floats 3.14 +-2.500 1.234568e\+04 0.0001")
            m.expect(rf"\[app {j}\] memory grows, 12 bytes long, compares 0")
            m.expect(rf"\[app {j}\] calloc gives zeros: 0")
            m.expect(rf"\[app {j}\] sorted 1 3 5 7 9")
            m.expect(rf"\[app {j}\] read back: written by the C runtime 42")
            m.expect(rf"\[app {j}\] atexit ran 1 time")
            m.expect(rf"\[job {j}\] done {crt} exited with 7")
            ok(f"a C program built by MSVC ({'/MD' if k == 0 else '/MT'}) runs: printf, memory, strings, qsort, files, atexit")
    finally:
        m.stop()


def arabic(ok, disk):
    """An Arabic name typed on the Arabic keyboard in the desktop terminal."""
    m = Machine(disk)
    try:
        m.expect("ironmind> ", 180)
        start = time.time()
        while not in_front(m.screen("13-arabic"), "Terminal"):
            assert time.time() < start + 30, "desktop was not drawn"
        m.type("mkdir /")
        m.monitor("sendkey alt-shift 20")  # to Arabic
        m.type("lvpfh")  # the keys of مرحبا
        m.monitor("sendkey alt-shift 20")  # back to English
        m.type(" /a\n")
        time.sleep(1)
        m.screen("13-arabic")
        m.send("ls /")
        m.expect("a/  .*مرحبا/")
        ok("Alt+Shift switches to Arabic, and an Arabic folder name typed in the terminal is made")
        m.send("echo بالعربي | wc -c")
        m.expect(r"\n15\n")
        ok("Arabic text goes through the shell as UTF-8")
    finally:
        m.stop()


def users(ok, disk):
    """Users, passwords, private homes, and rights checked by the kernel."""
    m = Machine(disk)
    try:
        m.expect("ironmind> ", 180)
        m.send("ls -l /")
        m.expect(r"drwxr-xr-x  root +-  etc")
        m.expect(r"drwxrwxrwx  root +-  tmp")
        m.send("useradd bob")
        m.expect("added bob, home folder /home/bob")
        m.send("passwd bob")
        m.expect("New password for bob: ")
        m.send("bobs-secret")
        m.expect("Again: ")
        m.send("bobs-secret")
        m.expect("password set for bob")
        assert "bobs-secret" not in m.log, "the password was shown"
        ok("root adds a user and sets a password that is never shown")

        m.send("su bob")
        m.expect("now bob, exit to go back")
        m.expect("bob@ironmind> ")
        m.send("whoami; echo $HOME; echo hi > /home/bob/note.txt; ls -l /home/bob")
        m.expect(r"bob\n/home/bob")
        m.expect(r"-rw-r--r--  bob  3  note.txt")
        m.send("cat /etc/users")
        m.expect("cat: /etc/users: permission denied")
        m.send("echo x > /etc/x")
        m.expect("permission denied")
        m.send("chmod 600 /home/bob/note.txt; ls -l /home/bob")
        m.expect(r"-rw-------  bob  3  note.txt")
        ok("bob writes in his home only, cannot read the password list")

        m.send("exit")
        m.expect("back to root")
        m.send("passwd")
        m.expect("New password for root: ")
        m.send("root-secret")
        m.send("root-secret")
        m.expect("new shells now start as guest")
        m.send("su guest")
        m.expect("guest@ironmind> ")
        m.send("cat /home/bob/note.txt")
        m.expect("permission denied")
        m.send("find / -name note.txt; echo found-end")
        m.expect("found-end")
        assert "/home/bob/note.txt" not in m.log[m.log.rfind("find / -name"):], "find shows a private file"
        m.send("su bob")
        m.expect("Password: ")
        m.send("wrong-guess")
        m.expect("su: wrong password", 20)
        m.send("su bob")
        m.expect("Password: ")
        m.send("bobs-secret")
        m.expect("bob@ironmind> ")
        m.send("cat /home/bob/note.txt")
        m.expect("hi")
        m.send("tree /home")
        m.expect(r"note.txt")
        ok("guest is kept out of bob's home, su needs bob's password")
        m.send("exit")
        m.send("exit")
        m.send("shutdown")
        m.p.wait(60)

        m = Machine(disk)
        m.expect("shells start as guest", 180)
        m.expect("guest@ironmind> ")
        m.send("touch /new.txt")
        m.expect("permission denied")
        m.send("su")
        m.expect("Password: ")
        m.send("root-secret")
        m.expect("now root")
        m.send("touch /new.txt; ls /new.txt")
        m.expect("/new.txt")
        ok("after a restart shells start as guest, and root needs its password")
    finally:
        m.stop()


def host(*args):
    """Use the disk tool on this computer, while IronMind is off."""
    return subprocess.run(["./disk.sh", *map(str, args)], cwd=HERE, check=True, capture_output=True, text=True).stdout


def after_restart(m, ok):
    m.expect(r"disk: \d+ MB used of 6\d MB", 180)
    m.send("cat /todo.txt")
    m.expect(r"buy more ram\nthen rest\n")
    m.send("run infer")
    correct = int(m.expect(r"\[job 1\] done loaded network: .* (\d+)/256 new points", 60)[1])
    assert correct >= 235, correct
    ok(f"after a restart the files are there, and the saved network gets {correct}/256 new points right")
    m.screen("8-restarted")
    m.send("mkdir /a")
    m.send("mv /todo.txt /a/list.txt")
    m.send("cat /a/list.txt")
    m.expect(r"buy more ram\nthen rest\n")
    m.send("rm /a")
    m.expect("rm: .*the folder is not empty")
    m.send("rm /a/list.txt")
    m.send("rm /a")
    m.send("ls")
    m.expect(r"apps/  big\.bin  etc/  home/  models/  tmp/\nironmind> ")
    ok("files can be moved and deleted")


def blank_disk(m, ok, path):
    m.expect("disk: the disk has no IronMind file system", 180)
    m.expect("ironmind> ")
    m.send("write /x hello")
    m.expect("write: .*the disk has no IronMind file system")
    m.send("format")
    m.expect("format: this erases everything")
    with open(path, "rb") as f:
        assert not f.read().strip(b"\0"), "an unknown disk was written to"
    m.send("format --erase")
    m.expect("the disk is now empty")
    m.send("write /x hello")
    m.send("cat /x")
    m.expect(r"\nhello\n")
    ok("an unknown disk is left alone until the user formats it")


def chat(m, ok):
    """Talk to a real model, from the shell and in the Chat window."""
    m.expect("ironmind> ", 180)
    m.send("write /note.txt hello")
    m.send("chat /note.txt")
    m.expect("chat: that is not a GGUF model file")
    m.send("ask hello")
    m.expect("ask: no model is loaded")
    m.send("chat")
    budget = int(m.expect(r"job 1 loads /models/test.gguf, using up to (\d+) MB", 60)[1])
    seconds = m.expect(r"\[job 1\] /models/test.gguf is ready after ([\d.]+) s", 900)[1]
    m.send("chat")
    m.expect("chat: a model is already loaded")
    m.send("ps")
    peak = int(m.expect(r" 1  chat +running +high +(\d+)K")[1]) >> 10
    assert peak <= budget, (peak, budget)
    ok(f"loads a model in {seconds} s, with {peak} of {budget} MB used")

    m.send("ask What is the capital of France?")
    m.expect(r"Paris", 900)
    speed = m.expect(r"\(\d+ tokens, ([\d.]+) per second, first after \d+ ms\)", 900)[1]
    ok(f"answers a question correctly, {speed} tokens per second")

    m.pointer = (640, 400)
    m.click(*ICONS["Chat"])
    m.type("which country is that city in?\n")  # needs the earlier messages
    time.sleep(1)
    m.send("run train")
    m.expect(r"\[job 2\] done", 900)
    ok("trains a network while the model answers")
    start = time.time()
    while True:
        at = m.screen("9-chat")
        if at(754, 656) == ACCENT:  # the Send button is active again
            break
        assert time.time() < start + 900, "no end to the answer"
        time.sleep(3)
    ok("answers in the Chat window, see screenshots/9-chat.png")

    m.type("count to one hundred\n")
    time.sleep(3)
    m.click(787, 663)  # Stop
    start = time.time()
    while m.screen("10-stopped")(754, 656)[0] != "f":  # lighter under the pointer
        assert time.time() < start + 120, "the answer was not stopped"
    m.click(697, 143)  # New chat
    ok("an answer can be stopped")
    m.send("agents 8")
    m.expect(r"\n\(8 agents: \d+ tokens in", 900)
    ok("eight agents share the chat's model and memory")
    m.send("kill 1")
    m.expect(r"\[job 1\] stopped")
    m.send("mem")
    m.expect(r"AI job pool +0 MB used")
    m.screen("11-models")
    ok("unloading the model returns all memory")

    m.send("write /models/test.gguf.sha256 " + "0" * 64)
    m.send("chat")
    m.expect(r"\[job \d+\] done could not load /models/test\.gguf: the file is not the one its \.sha256 file pins", 900)
    m.send("mem")
    m.expect(r"AI job pool +0 MB used")
    ok("a model that does not match its pinned SHA-256 is refused")


def chat_test(ok, model):
    disk = os.path.join(tempfile.mkdtemp(), "chat.img")
    host(disk, "create", os.path.getsize(model) * 3 // 2 >> 20)
    host(disk, "put", model, "/models/test.gguf")
    # Pinned to its SHA-256, which IronMind checks while loading.
    pin = os.path.join(os.path.dirname(disk), "pin")
    with open(model, "rb") as f, open(pin, "w") as out:
        out.write(hashlib.file_digest(f, "sha256").hexdigest() + "  test.gguf\n")
    host(disk, "put", pin, "/models/test.gguf.sha256")
    m = Machine(disk)
    try:
        chat(m, ok)
    except AssertionError as e:
        m.screen("failed")
        print(f"FAILED: {e}\n--- last output ---\n{m.log[-3000:]}")
        sys.exit(1)
    finally:
        m.stop()
        os.remove(disk)


def spin_shares(m, ids, seconds=6):
    """Start an endless job for each of ids, and return how much of a core each
    got: CPU time in ps against IronMind's own clock, over a few seconds."""
    for i in ids:
        m.send("run spin")
        m.expect(f"job {i} queued")
    time.sleep(2)

    def sample():
        m.send("uptime")
        now = float(m.expect(r"up (\d+\.\d{3}) s")[1])
        m.send("ps")
        used = [float(m.expect(rf" {i}  spin +running .*? (\d+\.\d\d)s")[1]) for i in ids]
        return now, used

    start, before = sample()
    time.sleep(seconds)
    end, after = sample()
    for i in ids:
        m.send(f"kill {i}")
        m.expect(rf"\[job {i}\] stopped")
    return [(b - a) / (end - start) for a, b in zip(before, after)]


def main():
    ok = lambda s: print("ok  ", s, flush=True)
    model = os.environ.get("MODEL")
    if "chat" in sys.argv:
        return chat_test(ok, model)
    if "users" in sys.argv:
        with tempfile.TemporaryDirectory() as folder:
            host(os.path.join(folder, "disk.img"), "create", 32)
            return users(ok, os.path.join(folder, "disk.img"))
    if "arabic" in sys.argv:
        with tempfile.TemporaryDirectory() as folder:
            host(os.path.join(folder, "disk.img"), "create", 32)
            return arabic(ok, os.path.join(folder, "disk.img"))
    if "apps" in sys.argv:
        with tempfile.TemporaryDirectory() as folder:
            host(os.path.join(folder, "disk.img"), "create", 32)
            return apps(ok, os.path.join(folder, "disk.img"))
    if "windows" in sys.argv:
        with tempfile.TemporaryDirectory() as folder:
            host(os.path.join(folder, "disk.img"), "create", 32)
            return windows(ok, os.path.join(folder, "disk.img"))
    if "team" in sys.argv:
        return team(ok, model)
    if "net" in sys.argv:
        with tempfile.TemporaryDirectory() as folder:
            host(os.path.join(folder, "disk.img"), "create", 32)
            return network(ok, os.path.join(folder, "disk.img"))
    if "music" in sys.argv:
        with tempfile.TemporaryDirectory() as folder:
            host(os.path.join(folder, "disk.img"), "create", 32)
            return music(ok, os.path.join(folder, "disk.img"))
    folder = tempfile.mkdtemp()
    disk, blob = os.path.join(folder, "disk.img"), os.path.join(folder, "big.bin")
    with open(blob, "wb") as f:
        f.write(random.Random(1).randbytes(3_000_001))
    host(disk, "create", 64)
    host(disk, "put", blob, "/big.bin")
    m = Machine(disk)
    try:
        pool, cores = map(int, m.expect(r"(\d+) MB for AI jobs, (\d+) processor cores", 180).groups())
        # As many as qemu.sh gives the machine.
        given = int(os.environ.get("CORES") or min(8, os.cpu_count()))
        assert cores == given, f"{cores} of {given} cores started"
        m.expect("ironmind> ")
        ok(f"boots on {cores} cores, {pool} MB for AI jobs")

        n = desktop(m, ok)
        m.send("run train")
        correct = int(m.expect(rf"\[job {n + 1}\] done loss [\d.]+, (\d+)/256 correct", 120)[1])
        assert correct >= 243, correct
        ok(f"trains a network, {correct}/256 correct")

        m.send("run bench 128")
        ok("vector benchmark, " + m.expect(rf"\[job {n + 2}\] done .*: ([\d.]+ GFLOPS)")[1])

        m.send("run hog --mem 12M")
        m.expect(rf"\[job {n + 3}\] failed memory allocation of \d+ bytes failed")
        ok("budget stops a job that asks for too much")

        m.send("run spin")
        m.expect(f"job {n + 4} queued")
        m.send("run spin --prio high")
        m.expect(f"job {n + 5} queued")
        m.send("run train")
        m.expect(rf"\[job {n + 6}\] done", 240)
        m.send("uptime")
        m.expect(r"\d+\.\d{3} s")
        ok("shell and training keep running next to two endless jobs")

        # Vector registers must survive switching between jobs that use them.
        m.send("run train")
        m.send("run train")
        a = m.expect(rf"\[job ({n + 7}|{n + 8})\] done (loss [\d.]+, \d+/256)", 400)[2]
        b = m.expect(rf"\[job ({n + 7}|{n + 8})\] done (loss [\d.]+, \d+/256)", 400)[2]
        assert a == b and f", {correct}/256" in a, (a, b)
        ok("two networks train at once with identical results")

        m.send(f"kill {n + 4}")
        m.expect(rf"\[job {n + 4}\] stopped")
        m.send(f"kill {n + 5}")
        m.expect(rf"\[job {n + 5}\] stopped")
        m.send("mem")
        m.expect(r"AI job pool +0 MB used")
        ok("killed jobs return all memory")

        shares = spin_shares(m, (n + 9, n + 10))
        if cores >= 3:
            # Each has a core of its own, next to the shell and desktop.
            assert min(shares) >= 0.85, (shares, cores)
        else:
            # They share with each other and the desktop: evenly, and most of it.
            assert sum(shares) >= 0.5 * cores and min(shares) >= 0.8 * max(shares), (shares, cores)
        ok(f"two endless jobs on {cores} cores each get {' and '.join(f'{s:.2f}' for s in shares)} of a core")

        big = pool * 6 // 10
        for i in (n + 11, n + 12):
            m.send(f"run spin --mem {big}M")
            m.expect(f"job {i} queued")
        m.send("ps")
        m.expect(rf" {n + 11}  spin +running")
        m.expect(rf" {n + 12}  spin +queued")
        m.send(f"kill {n + 11}")
        m.expect(rf"\[job {n + 11}\] stopped")
        m.send("ps")
        m.expect(rf" {n + 12}  spin +running")
        ok("a job that does not fit waits, then starts")

        m.send("run spin --mem 900G")
        m.expect("run: budget is larger")
        m.send("nonsense")
        m.expect("nonsense: command not found")
        ok("bad input is rejected")

        m.send("shutdown")
        m.p.wait(30)
        ok("shuts down")

        m = Machine(disk)
        after_restart(m, ok)
        m.send("cp /big.bin /copy.bin")
        m.send("shutdown")
        m.p.wait(60)
        host(disk, "get", "/copy.bin", blob + ".back")
        assert open(blob, "rb").read() == open(blob + ".back", "rb").read()
        ok("a 3 MB file copied in IronMind is identical on this computer")

        for delay in (0.1, 0.4, 0.9, 1.7):
            m = Machine(disk)
            m.expect("ironmind> ", 180)
            for i in range(60):
                m.send(f"cp /big.bin /copy{i % 4}.bin")
            time.sleep(delay)
            m.stop()
            # big, copy, up to four numbered copies, the model and /etc/users. More
            # would mean that fast input was garbled on the way to the shell.
            count = int(host(disk, "check").split()[0])
            assert 4 <= count <= 8, host(disk, "ls")
        ok(f"power cuts while writing damage nothing: {count} files are intact")

        blank = os.path.join(folder, "blank.img")
        with open(blank, "wb") as f:
            f.truncate(32 << 20)
        m = Machine(blank)
        blank_disk(m, ok, blank)
        m.stop()

        # QEMU sends movements to the newest mouse, here the USB one.
        m = Machine(blank, "-machine", "vmport=off", "-device", "usb-mouse,bus=usb.0")
        m.expect("ironmind> ", 180)
        time.sleep(3)
        m.pointer = (640, 400)
        m.click(*ICONS["Chat"])
        at = m.screen("12-plain-mouse")
        assert in_front(at, "Chat"), at(ICONS["Chat"][0], 788)
        m.send("lsusb")
        ok("a USB mouse, which only reports movements, works too, "
           + m.expect(r"mouse +([1-9]\d* reports)")[1])
        m.stop()

        music(ok, blank)
    except (AssertionError, subprocess.TimeoutExpired, subprocess.CalledProcessError) as e:
        print(f"FAILED: {e} {getattr(e, 'stderr', '')}\n--- last output ---\n{m.log[-3000:]}")
        sys.exit(1)
    finally:
        m.p.stdin.close()
        subprocess.run(["pkill", "-P", str(m.p.pid)])
        m.p.kill()
    if model:
        chat_test(ok, model)
    else:
        print("skipped: chatting with a model, because MODEL is not set")
    print("ALL PASSED")


if __name__ == "__main__":
    main()
