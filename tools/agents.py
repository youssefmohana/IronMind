"""Several AI agents asking one model at once: IronMind against Linux.

Each agent asks one of three questions. Three setups, for each number of agents:
  Linux, processes   one chat process per agent, sharing 8 threads
  Linux, batched     one process answers every agent (`chat ... agents`)
  IronMind           the `agents` command, 8 cores, in KVM
It is also a test: every agent's answer must be byte for byte the same in all
three, and the same as the question asked alone (seed 1). Each round starts with
another setup, and each run after a pause, so none always gets the hottest processor.

Run from the repository in WSL, after ./build.sh and
  cargo build --release -p llm --example chat
Usage: python3 tools/agents.py [agent counts, default 1,4,8] [rounds, default 1]"""
import os, re, select, statistics, subprocess, sys, time

from quiet import quiet

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
MODEL = os.path.expanduser("~/.cache/rustos-models/qwen2.5-coder-0.5b.gguf")
TARGET = os.environ.get("CARGO_TARGET_DIR", os.path.expanduser("~/.cache/rustos-target"))
EXE = os.path.join(TARGET, "release/examples/chat")
QUESTIONS = ["What is the capital of France?", "Write a Python function that reverses a string.",
             "Explain what a hash table is in two sentences."]
CORES = 8
# What one chat process keeps for itself, measured with this model.
PROCESS_MB = 350
PAUSE = 5  # seconds for the processor to cool down


def fnv(data: bytes) -> str:
    h = 0xcbf29ce484222325
    for b in data:
        h = ((h ^ b) * 0x100000001b3) & 0xFFFFFFFFFFFFFFFF
    return f"{h:016x}"


def asked(n):
    return [QUESTIONS[i % len(QUESTIONS)] for i in range(n)]


def linux_processes(n):
    """One process per agent. Times count from when the answers start, after loading."""
    threads = str(max(1, CORES // n))
    ps = [subprocess.Popen([EXE, MODEL, "ask", q], env=dict(os.environ, THREADS=threads),
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE) for q in asked(n)]
    agents = []
    for p in ps:
        out, err = p.communicate(timeout=1800)
        m = re.search(rb"first word after ([\d.]+) s, then ([\d.]+) tokens/s, \d+ of (\d+) drafted", err)
        first, speed, count = float(m[1]), float(m[2]), int(m[3])
        agents.append({"first": first, "done": first + (count - 1) / speed, "tokens": count, "answer": fnv(out[:-1])})
    return agents, max(a["done"] for a in agents)


def linux_batched(n):
    r = subprocess.run([EXE, MODEL, "agents", *asked(n)], env=dict(os.environ, THREADS=str(CORES)),
                       capture_output=True, timeout=1800)
    lines = re.findall(r"first word after ([\d.]+) s, done after ([\d.]+) s, (\d+) tokens, answer (\w+)", r.stderr.decode())
    agents = [{"first": float(f), "done": float(d), "tokens": int(t), "answer": a} for f, d, t, a in lines]
    total = float(re.search(r"tokens in ([\d.]+) s", r.stderr.decode())[1])
    return agents, total


def ironmind(n):
    efi = os.path.join(ROOT, "esp/EFI/BOOT/BOOTX64.EFI")
    p = subprocess.Popen(["docker", "run", "--rm", "-i", "--name", "ironmind-agents", "--device", "/dev/kvm",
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
                return m
            if time.time() > end:
                raise AssertionError(f"no {pattern!r}:\n{log[0][-1500:]}")
            if select.select([p.stdout], [], [], 0.2)[0]:
                log[0] += os.read(p.stdout.fileno(), 65536).decode("utf-8", "replace").replace("\r", "")

    try:
        expect("ironmind> ", 300)
        time.sleep(2)
        p.stdin.write(b"chat\n")
        expect(r"is ready after", 600)
        mark = len(log[0])
        p.stdin.write(f"agents {n}\n".encode())
        total = int(expect(r"\(\d+ agents: \d+ tokens in (\d+) ms", 1800)[1]) / 1000
        lines = re.findall(r"\[agent (\d+)\] \w+, first word after (\d+) ms, done after (\d+) ms, (\d+) tokens, answer (\w+)",
                           log[0][mark:])
        agents = [{"first": int(f) / 1000, "done": int(d) / 1000, "tokens": int(t), "answer": a} for _, f, d, t, a in lines]
        return agents, total
    finally:
        subprocess.run(["docker", "kill", "ironmind-agents"], capture_output=True)
        p.wait(60)


def fits(n):
    """Whether n chat processes fit, with some room: without it Linux once ended half of WSL."""
    free = int(re.search(r"MemAvailable: +(\d+) kB", open("/proc/meminfo").read())[1]) // 1024
    return n * PROCESS_MB < free * 0.8


def main():
    counts = [int(c) for c in (sys.argv[1] if len(sys.argv) > 1 else "1,4,8").split(",")]
    rounds = int(sys.argv[2]) if len(sys.argv) > 2 else 1
    setups = {"Linux, processes": linux_processes, "Linux, batched": linux_batched, "IronMind": ironmind}
    results, failures = {}, []
    for r in range(rounds):
        turn = list(setups.items())
        turn = turn[r % 3:] + turn[:r % 3]
        for n in counts:
            answers = {}
            for name, run in turn:
                if run is linux_processes and not fits(n):
                    print(f"{n} agents, {name}: not run, {n} times {PROCESS_MB} MB do not fit into the free memory", flush=True)
                    continue
                time.sleep(PAUSE)
                agents, total = quiet(lambda: run(n))
                assert len(agents) == n, f"{name}: {len(agents)} of {n} agents reported"
                tokens = sum(a["tokens"] for a in agents)
                results.setdefault((n, name), []).append((tokens / total, statistics.median(a["first"] for a in agents),
                                                         max(a["done"] for a in agents)))
                answers[name] = [a["answer"] for a in agents]
                print(f"{n} agents, {name}: {tokens} tokens in {total:.2f} s, {tokens / total:.1f} tokens/s, "
                      f"answers {answers[name]}", flush=True)
            if len({tuple(a) for a in answers.values()}) != 1:
                failures.append(f"{n} agents: answers differ: {answers}")
    print("\n| Agents | Setup | Tokens/s in all | First word, median | All done |\n|---|---|---|---|---|")
    for (n, name), rs in results.items():
        med = lambda k: statistics.median(r[k] for r in rs)
        print(f"| {n} | {name} | {med(0):.1f} | {med(1):.2f} s | {med(2):.2f} s |")
    for f in failures:
        print("FAIL:", f)
    sys.exit(1 if failures else 0)


if __name__ == "__main__":
    main()
