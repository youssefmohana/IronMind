"""One chat while other programs keep cores busy, IronMind against Linux, both with
8 processors. Every answer comes from a freshly loaded model: asked twice in one
conversation, the engine would copy its first answer.

The busy programs have the priority each system gives by default. "Linux, niced" is
what an administrator can do about it by hand: nice 19.

Run from the repository in WSL, after ./build.sh and
  cargo build --release -p llm --example chat
Usage: python3 tools/mixed.py [runs, default 3] [busy programs, default 4]"""
import re, statistics, subprocess, sys, time

from quiet import quiet
from agents import CORES, EXE, MODEL, QUESTIONS, ROOT, os, select

NAME = "ironmind-mixed"
QUESTION = QUESTIONS[1]
PAUSE = 2  # seconds for the processor to cool down


class IronMind:
    def __init__(self):
        efi = os.path.join(ROOT, "esp/EFI/BOOT/BOOTX64.EFI")
        self.p = subprocess.Popen(["docker", "run", "--rm", "-i", "--name", NAME, "--device", "/dev/kvm",
                                   "-v", f"{os.path.dirname(MODEL)}:/models:ro", "-e", "DATA=/tmp", "-e", f"CORES={CORES}",
                                   "-e", "DISK_MB=1024", "-v", efi + ":/rustos/esp/EFI/BOOT/BOOTX64.EFI:ro", "rustos",
                                   "bash", "/rustos/start.sh"],
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, bufsize=0)
        self.log, self.mark = "", 0

    def expect(self, pattern, timeout=60):
        end = time.time() + timeout
        while not (m := re.search(pattern, self.log[self.mark:])):
            assert time.time() < end, f"no {pattern!r}:\n{self.log[-1500:]}"
            if select.select([self.p.stdout], [], [], 0.2)[0]:
                self.log += os.read(self.p.stdout.fileno(), 65536).decode("utf-8", "replace").replace("\r", "")
        self.mark += m.end()
        return m

    def send(self, line):
        self.p.stdin.write(line.encode() + b"\n")

    def job(self, command):
        self.send(command)
        return self.expect(r"job (\d+) queued")[1]

    def ask(self, busy):
        self.send("chat --seed 1")
        chat = self.expect(r"\[job (\d+)\] \S+ is ready after")[1]
        jobs = [self.job("run spin") for _ in range(busy)]
        self.send(f"ask {QUESTION}")
        m = self.expect(r"\n\(\d+ tokens, ([\d.]+) per second, first after (\d+) ms\)", 200)
        for j in [*jobs, chat]:
            self.send(f"kill {j}")
        time.sleep(PAUSE)
        return float(m[1]), int(m[2])


def linux(busy, nice=0):
    # Held to as many processors as IronMind's virtual machine has.
    here = ["taskset", "-c", f"0-{CORES - 1}"]
    loops = [subprocess.Popen(["nice", "-n", str(nice), *here, "sh", "-c", "while :; do :; done"]) for _ in range(busy)]
    try:
        r = subprocess.run([*here, EXE, MODEL, "ask", QUESTION], env=dict(os.environ, THREADS=str(CORES)),
                           capture_output=True, text=True, errors="replace", timeout=200)
    finally:
        for p in loops:
            p.kill()
            p.wait()
    m = re.search(r"first word after ([\d.]+) s, then ([\d.]+) tokens/s", r.stderr)
    time.sleep(PAUSE)
    return float(m[2]), round(float(m[1]) * 1000)


def main():
    runs = int(sys.argv[1]) if len(sys.argv) > 1 else 3
    busy = int(sys.argv[2]) if len(sys.argv) > 2 else 4
    results = {}

    def add(name, result):
        results.setdefault(name, []).append(result)
        print(f"{name}: {result[0]} tokens/s, first word after {result[1]} ms", flush=True)

    machine = IronMind()
    try:
        machine.expect("ironmind> ", 120)
        time.sleep(PAUSE)
        # In turns, and the virtual machine stands still while Linux is measured.
        for _ in range(runs):
            add("IronMind, alone", quiet(lambda: machine.ask(0)))
            add(f"IronMind, {busy} busy", quiet(lambda: machine.ask(busy)))
            subprocess.run(["docker", "pause", NAME], capture_output=True)
            time.sleep(PAUSE)
            add("Linux, alone", quiet(lambda: linux(0)))
            add(f"Linux, {busy} busy", quiet(lambda: linux(busy)))
            add(f"Linux, niced, {busy} busy", quiet(lambda: linux(busy, 19)))
            subprocess.run(["docker", "unpause", NAME], capture_output=True)
            time.sleep(PAUSE)
    finally:
        subprocess.run(["docker", "unpause", NAME], capture_output=True)
        subprocess.run(["docker", "kill", NAME], capture_output=True)
        machine.p.wait(60)
    print(f"\n| {CORES} cores, medians of {runs} | Answers | First word |\n|---|---|---|")
    for name, r in results.items():
        print(f"| {name} | {statistics.median(x[0] for x in r):.1f} tokens/s | {statistics.median(x[1] for x in r):.0f} ms |")


if __name__ == "__main__":
    main()
