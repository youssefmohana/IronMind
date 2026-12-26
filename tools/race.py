"""One chat, IronMind against Linux: load the model, then ask three questions in
one conversation. Runs alternate, each round starts with another contestant and each run
after a pause, so none always gets the hottest processor. The table gives medians.
Both must give the same answers.

A third contestant, "Linux VM", runs that same program under Linux in the same
virtual machine as IronMind (QEMU with KVM, 8 cores, in Docker): the kernel WSL2
itself runs on, booted with an initramfs that holds the program and the model.
Both are then nested the same way, which the plain Linux run is not.

Those two have the model in memory before they start. IronMind reads it from its
virtual NVMe disk, so "Linux VM, disk" does as well: the same machine with the model
on an ext4 disk that nothing has read yet.

Run from the repository in WSL, after ./build.sh and
  cargo build --release -p llm --example chat
  RUSTFLAGS="-C target-feature=+crt-static" CARGO_TARGET_DIR=~/.cache/rustos-static \\
    cargo build --release -p llm --example chat --target x86_64-unknown-linux-gnu
Usage: python3 tools/race.py [runs, default 3; a multiple of 3 is fairest]"""
import re, shutil, statistics, subprocess, sys, tempfile, time

from quiet import quiet
from agents import CORES, EXE, MODEL, QUESTIONS, fnv, os, select, ROOT


PAUSE = 5  # seconds for the processor to cool down


def linux():
    r = subprocess.run([EXE, MODEL, "ask", *QUESTIONS], env=dict(os.environ, THREADS=str(CORES)), capture_output=True, timeout=1800)
    err = r.stderr.decode()
    load = float(re.search(r"loaded in ([\d.]+) s", err)[1])
    runs = re.findall(r"first word after ([\d.]+) s, then ([\d.]+) tokens/s", err)
    # One answer per line of output, as IronMind prints them.
    return load, [float(f) for f, _ in runs], [float(s) for _, s in runs], fnv(r.stdout.strip())


WSL_KERNEL = "/mnt/c/Program Files/WSL/tools/kernel"
STATIC = os.path.expanduser("~/.cache/rustos-static/x86_64-unknown-linux-gnu/release/examples/chat")
CPIO = os.path.expanduser("~/.cache/rustos-race-linux.cpio")
EXT4 = os.path.expanduser("~/.cache/rustos-race-linux.ext4")


def cpio(out, entries):
    """A newc archive, as the Linux kernel unpacks an initramfs: (name, mode, device, path of the data)."""
    with open(out, "wb") as f:
        for i, (name, mode, dev, path) in enumerate(entries + [("TRAILER!!!", 0, 0, None)]):
            size = os.path.getsize(path) if path else 0
            n = name.encode() + b"\0"
            head = b"070701" + b"".join(b"%08X" % v for v in (i + 1, mode, 0, 0, 1, 0, size, 0, 0, dev >> 8, dev & 0xFF, len(n), 0))
            f.write(head + n + b"\0" * (-(len(head) + len(n)) % 4))
            if path:
                with open(path, "rb") as src:
                    while chunk := src.read(1 << 24):
                        f.write(chunk)
                f.write(b"\0" * (-size % 4))


def linux_vm(disk=False):
    if not os.path.exists(CPIO) or os.path.getmtime(CPIO) < max(os.path.getmtime(STATIC), os.path.getmtime(MODEL)):
        cpio(CPIO, [("dev", 0o40755, 0, None), ("dev/console", 0o20600, 5 << 8 | 1, None),
                    ("chat", 0o100755, 0, STATIC), ("model.gguf", 0o100644, 0, MODEL)])
    if disk and (not os.path.exists(EXT4) or os.path.getmtime(EXT4) < os.path.getmtime(CPIO)):
        with tempfile.TemporaryDirectory() as root:
            os.mkdir(os.path.join(root, "dev"))
            shutil.copy(STATIC, os.path.join(root, "chat"))
            shutil.copy(MODEL, os.path.join(root, "model.gguf"))
            size = (os.path.getsize(MODEL) >> 20) + 100
            subprocess.run(["mkfs.ext4", "-q", "-F", "-d", root, EXT4, f"{size}M"], check=True)
    quoted = " ".join(f'"{q}"' for q in QUESTIONS)
    # Unknown name=value words become the program's environment; those after -- its arguments.
    start = "root=/dev/nvme0n1 ro init=/chat" if disk else "rdinit=/chat"
    line = f"console=ttyS0 quiet panic=-1 {start} THREADS={CORES} -- /model.gguf ask {quoted}"
    source = ["-drive", "if=none,id=disk,format=raw,readonly=on,file=/disk", "-device", "nvme,drive=disk,serial=race"] if disk else ["-initrd", "/initrd"]
    # The model is in memory twice while it loads (the initramfs, then the program's copy): 3 GB, not 2.
    r = subprocess.run(["docker", "run", "--rm", "--name", "linux-race", "--device", "/dev/kvm",
                        "-v", f"{WSL_KERNEL}:/kernel:ro", "-v", f"{CPIO}:/initrd:ro",
                        *(["-v", f"{EXT4}:/disk:ro"] if disk else []), "rustos",
                        "qemu-system-x86_64", "-machine", "q35", "-accel", "kvm", "-cpu", "host", "-smp", str(CORES),
                        "-m", "3G", "-mem-prealloc", "-kernel", "/kernel", *source, "-append", line,
                        "-nographic", "-nodefaults", "-serial", "stdio", "-no-reboot"],
                       capture_output=True, timeout=1800)
    out = r.stdout.decode("utf-8", "replace").replace("\r", "")
    load = re.search(r"loaded in ([\d.]+) s", out)
    if not load:
        raise AssertionError(f"Linux VM did not load the model:\n{out[-1500:]}")
    after = out[load.end():]
    marks = list(re.finditer(r"\[.*first word after ([\d.]+) s, then ([\d.]+) tokens/s.*\]", after))
    answers, start = [], 0
    for m in marks:
        answers.append(after[start:m.start()].strip())
        start = m.end()
    return float(load[1]), [float(m[1]) for m in marks], [float(m[2]) for m in marks], fnv("\n".join(answers).encode())


def ironmind():
    efi = os.path.join(ROOT, "esp/EFI/BOOT/BOOTX64.EFI")
    p = subprocess.Popen(["docker", "run", "--rm", "-i", "--name", "ironmind-race", "--device", "/dev/kvm",
                          "-v", f"{os.path.dirname(MODEL)}:/models:ro", "-e", "DATA=/tmp", "-e", f"CORES={CORES}",
                          "-e", "DISK_MB=1024", "-v", efi + ":/rustos/esp/EFI/BOOT/BOOTX64.EFI:ro", "rustos",
                          "bash", "/rustos/start.sh"],
                         stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, bufsize=0)
    log = [""]

    def expect(pattern, timeout):
        end, mark = time.time() + timeout, len(log[0])
        while True:
            m = re.search(pattern, log[0][mark:])
            if m:
                return m, log[0][mark:mark + m.start()]
            if time.time() > end or re.search(r"\] failed ", log[0][mark:]):
                raise AssertionError(f"no {pattern!r}:\n{log[0][-1500:]}")
            if select.select([p.stdout], [], [], 0.2)[0]:
                log[0] += os.read(p.stdout.fileno(), 65536).decode("utf-8", "replace").replace("\r", "")

    try:
        expect("ironmind> ", 300)
        time.sleep(2)
        p.stdin.write(b"chat --seed 1\n")
        load = float(expect(r"is ready after ([\d.]+) s", 600)[0][1])
        firsts, speeds, answers = [], [], []
        for q in QUESTIONS:
            p.stdin.write(f"ask {q}\n".encode())
            m, before = expect(r"\n\(\d+ tokens, ([\d.]+) per second, first after (\d+) ms\)", 900)
            speeds.append(float(m[1]))
            firsts.append(int(m[2]) / 1000)
            # The answer follows the echoed command.
            answers.append(before.split(f"ask {q}\n", 1)[-1].strip())
        return load, firsts, speeds, fnv("\n".join(answers).encode())
    finally:
        subprocess.run(["docker", "kill", "ironmind-race"], capture_output=True)
        p.wait(60)


def main():
    runs = int(sys.argv[1]) if len(sys.argv) > 1 else 3
    contestants = [("Linux", linux), ("IronMind", ironmind)]
    if os.path.exists(WSL_KERNEL) and os.path.exists(STATIC):
        contestants[1:1] = [("Linux VM", linux_vm), ("Linux VM, disk", lambda: linux_vm(disk=True))]
    results = {name: [] for name, _ in contestants}
    for i in range(runs):
        for name, run in contestants[i % len(contestants):] + contestants[:i % len(contestants)]:
            time.sleep(PAUSE)
            load, firsts, speeds, answers = quiet(run)
            results[name].append((load, statistics.median(firsts), statistics.median(speeds), answers))
            print(f"run {i + 1}, {name}: loaded in {load:.2f} s, first word {statistics.median(firsts):.2f} s, "
                  f"{' '.join(f'{s:.1f}' for s in speeds)} tokens/s, answers {answers}", flush=True)
    print(f"\n| {CORES} cores | Loading | First word | Answers |\n|---|---|---|---|")
    for name, rs in results.items():
        med = lambda k: statistics.median(r[k] for r in rs)
        print(f"| {name} | {med(0):.2f} s | {med(1):.2f} s | {med(2):.1f} tokens/s |")
    same = {r[3] for rs in results.values() for r in rs}
    print("answers: the same in every run" if len(same) == 1 else f"answers differ: {same}")


if __name__ == "__main__":
    main()
