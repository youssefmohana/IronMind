# Council report: making IronMind win on AI work

24 December 2026. Six viewpoints, one reviewer (Claude), working from the source and from measurements on one laptop: Intel i7-9750H, 8 of 12 threads, QEMU with KVM in Docker in WSL2, Qwen2.5-Coder 0.5B. Medians of 3 to 4 runs, and runs vary by about 10%. Where two comparisons disagree, this report uses the last one: the tested build, with all contestants taking turns.

Numbers marked **measured** come from this laptop. Numbers marked *estimate* are arithmetic from measured ones, and need the test named beside them before anyone quotes them.

## 1. Executive summary

- **The single-chat gap is down to 9%, from 19%.** 36.7 tokens/s against 40.4 for Linux in the same virtual machine (measured). An earlier comparison today gave 3%, so read it as 3 to 9%. The cause was a bug in the kernel, not in the model engine: a helper core that got the chat while asleep went on counting as asleep, so every piece of shared work woke all cores. Fixed in `kernel/src/smp.rs`.
- **Loading takes half the time it did: 0.36 s, from 0.7 s (measured).** Linux needs 0.29 s when the file is already in memory, and 0.52 s from the same kind of virtual disk that IronMind reads.
- **The strongest case for IronMind is mixed work.** With 4 busy programs beside it, one chat on Linux falls from 44.4 to 21.8 tokens/s. On IronMind it goes from 42.8 to 40.5 (measured, default priorities on both). An administrator can get most of it back on Linux with `nice`: 40.3.
- **The next limit to remove is unbroken memory.** A job must fit in one block of physical memory. A PC with 4 GB therefore runs a *smaller* largest job (1,501 MB) than one with 2 GB (1,725 MB).
- **Three ideas in the brief should not be built:** a spin-or-park policy for helper cores, a larger kernel heap for big models, and splitting a 0.5B model across machines. Section 2 gives the measurement or arithmetic behind each.

## 2. Findings by council member

### Scheduler and concurrency architect

**Bottleneck, fixed.** `ASLEEP` was a counter that only the idle loop took back. It is now one bit per core, cleared when the core gets a task (`smp::got_task`, called from `sched::switch`). In a slow run the virtual processors slept and woke 2,352 times a second and QEMU spent 53% of a core on it, against 294 times and 5% in a good run. Lowest answer in 3 runs: 17.2 tokens/s before, 33.4 after, though Linux also had a slow answer (26.6) in that comparison.

**Priority inversion: looked for, found small.** Only one job at a time can share work between cores (`OWNER` in `smp.rs`). A chat that finds it taken works alone for that one product. Next to low-priority `train` jobs started one after another, the chat went from 42.3 to 41.5 tokens/s (measured), because a job gives the slot back after every product. No change recommended until a workload shows more than 10%.

**One core does nothing, and it does not matter yet.** Core 0 cannot help with shared work. Eight equal pieces of 200 µs take 403 µs, against 203 µs on Linux. Sending jobs to core 0 first brought that to 210 µs, but chat, 8 agents and the mixed load did not gain (38.2 tokens/s with it and 39.1 without, 115 with and 119 without). Tried and removed. Worth another look for models limited by the processor rather than by memory.

**Prefetching weights with idle cores: no.** An answer already reads weights at about 13 of the 15 to 17 GB/s this memory delivers, so there is little left to prefetch with.

### Memory and page-fault specialist

**Where loading time goes (measured, 0.39 s in all):**

| Stage | Time | |
|---|---|---|
| Clearing the job's memory | 77 ms | Before the file is opened |
| Reading from the disk | 105 ms | Mostly overlaps with converting |
| Checksum | 25 ms | On all cores |
| Converting weights | the rest | On all cores; Linux does the same work |

Page faults are not the cause. Memory is mapped before the job starts, so there is nothing to prefault.

**Done:** all cores clear the memory (`kernel/src/windows.rs`), and a program no longer clears again what the kernel gave it clean (`alloc_zeroed` in `rt/src/lib.rs`). The second part matters because a chat reserves about 400 MB for conversations.

**Next: clear memory when a job ends, not when the next one starts.** Idle helpers clear freed arenas, and `open_arena` passes on whether a block is clean. Files: `kernel/src/memory.rs`, `kernel/src/smp.rs`, `kernel/src/windows.rs`. Expected: 0.39 s to about 0.32 s (*estimate*: the 77 ms above). Safety: a block counts as clean only after the whole of it was written, and a job that takes a block still being cleared waits or clears the rest itself. Test: a job fills its memory and ends, and the next one checks that it reads only zeros.

**The kernel heap's 1/64 share does not limit models.** Weights live in the job's own arena, and 1 GB pages need almost no page tables. The heap holds drivers, the file system and the screen. Leave it.

**The real limit: one unbroken block per job.** The pool keeps up to 8 separate blocks, and a job must fit in one. Two steps:

1. Choose the *smallest* block that fits in `open_arena`, instead of the first, which is the largest. That keeps large blocks whole. A few lines, no risk to safety. Expected: more large jobs start while small ones run; no effect on an empty machine. Test: start 8 small jobs, then the largest one `mem` reports as possible before them.
2. Map several blocks to one unbroken range of addresses for ring-3 programs. This gives up "address equals physical address" for those jobs, which the NVMe driver relies on when it reads straight into a program's memory. High effort. Expected on 4 GB: largest job from 1,501 MB to about 3,500 MB (*estimate*: the whole pool).

**More than 56 jobs at once.** The limit is the 64-bit mask of waiting tasks in `sched::Mutex`. Two words instead of one lift it to 120. It only matters from 4 GB up, since the pool gives 32 MB per job. Low priority: no workload has asked for it.

### LLM engine and kernel fusion engineer

**The spin-or-park policy cannot pay.** Handing out work costs 2.3 µs on IronMind and 1.7 µs on Linux (measured). At about 190 times per token, the difference is 0.1 ms of a 25 ms token, or 0.5%. Keeping helpers inside the program is already known to make 8 agents unsteady. Do not build it.

**One chat waits for memory, on both systems.** Each token reads about 293 MB of weights. More speed means fewer bytes per *answer*, and there are two ways:

- **Longer guesses.** The engine unpacks weights once for up to 8 tokens, but guesses at most 4 ahead (`DRAFTS` in `llm/src/lib.rs`). Raising that to 7 costs little per extra token since round 9. When an answer repeats earlier text, guessing already gives 126 to 135 tokens/s (measured, the same question asked twice). Ordinary answers gain nothing: 0 to 1 of 84 tokens were guessed. Expected: up to 1.5 times for editing code, 0% for new text (*estimate*). Test: a race question that asks for a small change to a given function.
- **A smaller model that guesses.** Works for new text too, but needs a second model in memory. Only sensible for models of 3B and up.

Both help Linux equally, since it runs the same engine. They make IronMind better, not better *than Linux*.

**AVX-512:** this processor has none, and a memory-bound loop would not gain from it. Skip it until there is hardware to test on.

**Eight agents: 101.5 tokens/s (measured)**, against 97.0 on Linux with one batched process and 43.0 with a process each. The three IronMind runs were 94, 102 and 110. The fixes did not change this number beyond noise: it was 104.6 before them.

### Security and isolation architect

**Nothing here weakens a wall.** Ring 3, WebAssembly by default and memory budgets are unchanged. The one change near a boundary is clearing memory: programs still receive only cleared memory. `hello-rust` now also checks that memory a program used and freed comes back clear.

**CPU budgets are close.** Each job's ticks are counted already (`cpu_ticks` in `sched.rs`). A `--cpu 25%` limit is a check in `pick`: a job over its share for this second waits for the next. One gap must be closed first: the time helper cores spend on a job's shared work is not charged to it, so a parallel job would look 8 times cheaper than it is. Files: `kernel/src/sched.rs`, `smp.rs`, `shell.rs`. Expected: a limited job stays within 5 points of its share (*estimate*). Test: `run spin --cpu 25%`, then `ps`.

**Disk bandwidth: wait.** Reads go through one file system lock, so a large read already delays others by up to one request. Measure that delay first. A limit without a known problem is feature creep.

**Before any use on open networks:** the team encryption is written here and not audited, as [Teams](teams.md) says. That outranks every feature in this section.

### Swarm and distributed systems engineer

**Splitting a 0.5B model across machines would make it slower.** A token takes 25 ms and its layers must run one after another, so splitting saves no time and adds a network trip per machine. It makes sense only for a model that fits in no single machine. Build it when such a model is the goal, by layers: about 3.6 KB per token crosses each link (896 values of 4 bytes).

**What does scale: whole questions.** `ask` already goes to a machine with a model loaded. Sending 8 agents' questions to *n* machines should give nearly *n* times the tokens, since the machines share nothing. Files: `kernel/src/team.rs`, `kernel/src/session.rs`. Expected: 2 real machines, about 1.9 times (*estimate*). Several virtual machines on one laptop cannot show this, since they share its memory. It needs two real PCs.

**The 0.1 s for a command on 11 machines** was measured with 12 virtual machines on one laptop, so it mostly measures the laptop. Profile it on real machines before optimizing it.

**Size.** Of the 4.1 MB desktop, about 1.3 MB is fonts and pictures stored uncompressed, and about 0.5 MB is built-in programs. The logo at 300 pixels alone is 360 KB. Compressing pictures and fonts: 4.1 MB to about 3.3 MB (*estimate*). The node has none of the pictures; its 2.8 MB is mostly code. Low value: a node already boots with 96 MB of memory.

### Competitive strategist

"Winning over any OS" cannot be measured. These five can, and each matters to someone who chooses a system for AI at the edge:

| | Measure | IronMind | Ubuntu (WSL2) | Status |
|---|---|---|---|---|
| 1 | Chat speed kept next to 4 busy programs, default settings | **95%** | 49% (91% with `nice`) | Measured |
| 2 | 8 agents, one model | **101.5 tokens/s** | 43.0 with a process each, 97.0 batched | Measured |
| 3 | From cold disk to a loaded model | **0.36 s** | 0.52 s | Measured; Linux ranged from 0.37 to 0.72 |
| 4 | Agents that survive a program that takes all memory | to do | to do | Scenario B below |
| 5 | Memory the system itself needs | **96 MB** for a node | to do | Half measured |

Do not claim single chat as a win: Linux leads. SHA-256 and memory speed are ties. Saying so makes the other claims believable.

## 3. Priority matrix

Score = impact × confidence ÷ risk, each from 1 to 5.

| | Change | Impact | Confidence | Risk | Score | State |
|---|---|---|---|---|---|---|
| 1 | Wake-up fix in `smp.rs` | 5 | 5 | 1 | **25** | Done |
| 2 | Mixed-workload benchmark | 5 | 5 | 1 | **25** | Done, `tools/mixed.py` |
| 3 | Clear memory on all cores, and once | 3 | 5 | 1 | **15** | Done |
| 4 | Smallest block that fits | 2 | 5 | 1 | **10** | Next |
| 5 | Clear freed memory while idle | 3 | 4 | 2 | **6** | Next |
| 6 | Guess up to 7 tokens ahead | 2 | 3 | 1 | **6** | Next |
| 7 | CPU budgets | 3 | 4 | 2 | **6** | Next |
| 8 | Agents across machines | 4 | 3 | 3 | **4** | Needs two PCs |
| 9 | Jobs across memory blocks | 4 | 4 | 5 | **3** | Design first |
| 10 | More than 56 jobs | 1 | 5 | 2 | **2.5** | When needed |
| – | Spin-or-park policy, AVX-512, splitting small models | | | | | Do not build |

## 4. Benchmark proposals

**A. Chat in a crowd (built).** One chat, then the same chat with 4 programs that keep cores busy.

    python3 tools/mixed.py        # runs, busy programs

| 8 cores, medians of 3 | Answers | First word |
|---|---|---|
| IronMind, alone | 42.8 tokens/s | 115 ms |
| IronMind, 4 busy | **40.5 tokens/s** | **144 ms** |
| Linux, alone | **44.4 tokens/s** | **90 ms** |
| Linux, 4 busy | 21.8 tokens/s | 200 ms |
| Linux with `nice`, 4 busy | 40.3 tokens/s | 230 ms |

To be fair to Linux: part of its loss comes from how the engine shares work there, with threads that spin while they wait. A pool that sleeps would lose less in a crowd and be slower alone.

**B. The greedy neighbour.** 8 agents answer while a program takes memory without end: `agents 8` with `run hog --mem 64M`, against the same on Linux in a 2 GB virtual machine, first with default settings and then with a cgroup limit. Measure whether the agents finish, their tokens/s and what was killed. IronMind should end only `hog`. What Linux does is **not measured yet**, so no claim should be made: its OOM killer may well pick the right program.

**C. A full edge box.** 8 agents, one WebAssembly app and one `train` at once, for 60 seconds. Measure tokens/s, the slowest first word and training steps. Pass: agents keep 80% of their speed alone.

## 5. Risks

| What could go wrong | How it shows |
|---|---|
| A sleeping core misses its wake-up | Shared work still finishes, only slower: 8 agents under 85 tokens/s in `tools/agents.py` |
| A program sees another's data through uncleared memory | The memory check in `hello-rust`, run by `test.py` |
| Longer guesses change answers | Checksums in `tools/race.py` and `tools/agents.py`: every run must match |
| Clearing while idle slows a running chat | `tools/mixed.py`: the chat must keep 90% |
| A benchmark flatters IronMind | Same engine, same virtual machine, turns alternating, and no other virtual machine running (`docker ps`) |

The last one is not theory. Two comparisons made for this report were thrown out: one had a forgotten virtual machine running beside it, and one repeated a question, which the engine then answered by copying itself.

## 6. Success criteria

| Goal in the brief | Result | |
|---|---|---|
| Single chat within 10% of Linux's 41.9 tokens/s | 36.7: 12% under that figure, 9% under Linux the same day (40.4) | Met against the same day's Linux, not against 41.9 |
| At least 100 tokens/s with 8 agents | 101.5, runs from 94 to 110 | Met, with no margin |
| Loading in 0.4 s or less | 0.36 s, runs from 0.34 to 0.40 | Met |
| More than 56 jobs at once | Unchanged | Not met; items 4, 9 and 10 |
| A mixed workload where Linux degrades and IronMind does not | 95% against 49% of chat speed kept | Met for processor time; memory (scenario B) not measured |
