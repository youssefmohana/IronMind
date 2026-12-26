"""`run bench` in IronMind against the same tests on Linux, medians of several runs.
Runs alternate, and IronMind's virtual machine is paused while Linux is measured:
a running one takes processor time from it.

Run from the repository in WSL, after ./build.sh and
  cargo build --release -p bench --example suite
Usage: [CORES=12] python3 tools/suite.py [runs, default 6]"""
import re, statistics, subprocess, sys, time

from quiet import quiet
from agents import ROOT, TARGET, os, select

CORES = os.environ.get("CORES", str(os.cpu_count()))
NAME = "ironmind-suite"
PAUSE = 3  # seconds for the processor to cool down
RESULT = re.compile(r"(?:AI|security)\s+(.+?)\s{2,}([\d.]+) (GFLOPS|GB/s|MB/s)")


def docker(command):
    subprocess.run(["docker", command, NAME], capture_output=True)


def main():
    runs = int(sys.argv[1]) if len(sys.argv) > 1 else 6
    efi = os.path.join(ROOT, "esp/EFI/BOOT/BOOTX64.EFI")
    p = subprocess.Popen(["docker", "run", "--rm", "-i", "--name", NAME, "--device", "/dev/kvm", "-e", "DATA=/tmp",
                          "-e", f"CORES={CORES}", "-e", "DISK_MB=64", "-v", efi + ":/rustos/esp/EFI/BOOT/BOOTX64.EFI:ro",
                          "rustos", "bash", "/rustos/start.sh"],
                         stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, bufsize=0)

    def until(text, timeout):
        log, end = "", time.time() + timeout
        while text not in log:
            assert time.time() < end, f"no {text!r}:\n{log[-1500:]}"
            if select.select([p.stdout], [], [], 0.2)[0]:
                log += os.read(p.stdout.fileno(), 65536).decode("utf-8", "replace").replace("\r", "")
        return log

    results = {}

    def ironmind():
        p.stdin.write(b"run bench --mem 256M\n")
        return until("tests, see the log", 60)

    def linux():
        suite = os.path.join(TARGET, "release/examples/suite")
        return subprocess.run([suite], env=dict(os.environ, THREADS=CORES), capture_output=True, text=True, check=True).stdout

    def add(system, log):
        found = RESULT.findall(log)
        assert found, f"no results from {system}:\n{log[-1500:]}"
        for name, value, unit in found:
            results.setdefault((name, unit), {}).setdefault(system, []).append(float(value))
        print(f"{system}: " + ", ".join(f"{name} {value} {unit}" for name, value, unit in found), flush=True)

    try:
        until("ironmind> ", 120)
        for _ in range(runs):
            time.sleep(PAUSE)
            add("IronMind", quiet(ironmind))
            docker("pause")
            time.sleep(PAUSE)
            add("Linux", quiet(linux))
            docker("unpause")
    finally:
        docker("unpause")
        docker("kill")
        p.wait(60)
    print(f"| {CORES} cores, medians of {runs} | IronMind | Linux | IronMind ÷ Linux |\n|---|---|---|---|")
    for (name, unit), r in results.items():
        ours, linux = statistics.median(r["IronMind"]), statistics.median(r["Linux"])
        print(f"| {name} | {ours:.1f} {unit} | {linux:.1f} {unit} | {ours / linux:.2f} |")


if __name__ == "__main__":
    main()
