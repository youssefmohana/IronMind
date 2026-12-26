# Roadmap and limits

[← Back to IronMind](../README.md)

What is done, what comes next and what does not work yet. All of it is about IronMind 0.6.

A fourth report, [security and AI benchmarks](security-and-ai-benchmarks.md), measures attacks, containment and speed, lists what is unproven, and orders what comes next.

## What the council chose to do next

Two reports weighed what is worth building, with a measurement behind each choice: the [council report](council-report.md) and the [interface and speed plan](interface-and-speed-plan.md). A third, the [developer desktop plan](developer-desktop-plan.md), covers the tools for a working day: editor, terminal, builds, Git, packages, and changes that wait for your yes. The first two in short:

<p align="center"><img src="../diagrams/roadmap.svg" alt="The council's plan in five steps: measure, feel, agents, swarm, mixed work" width="900"></p>

| Step | Work | Done when | |
|---|---|---|---|
| **0 Measure** | A command for every number in the plan | Two runs agree within 15% | Built: `./iron bench` |
| **1 Feel** | Redraw only what changed, show each token as it arrives, look for keys every 1 ms, clear memory while idle | Key to screen 4 ms, at most 16; model loads in 0.30 s | Built |
| **2 Agents** | Conversation memory in blocks, a queue with shares | 32 agents at 115 tokens/s in a 2 GB machine | Built |
| **3 Swarm** | Agents spread over real PCs | 2 PCs at least 1.8 times one | Not started: needs a second PC |
| **4 Mixed work** | Processor budgets, windows for sandboxed apps, the Agent Deck | A chat keeps 90% beside 4 busy programs, 8 agents and an app | Built |

**From the developer desktop plan, built:** held changes with `review` and `accept`, the editor with tabs and many places at once, colours for code, local Git, a build machine with `iron build`, `test`, `run`, `watch` and `fix`, signed packages with rights, `??`, line completion, commit drafts, workspaces, shared screens and three themes.

**From the plans, not built, and why:**

| Left out | Reason |
|---|---|
| Agents across machines, real PCs, GPUs | Need a second PC, a real one to start on, or a graphics card given to a virtual machine |
| Compilers inside IronMind | A port of LLVM is a project of its own; the build machine covers daily work |
| HTTPS inside IronMind | Needs an audited TLS library that builds without `std`; Git and packages go through the build machine, or carry signatures |
| The WebAssembly interpreter in ring 3 | Would put a second wall around apps. The first plan after this one |
| Several terminals | Each shell keeps 62 MB for itself; the sizes have to become flexible first |
| A job larger than one block of memory | Needs address translation in the disk driver |
| Shared screen as the default | Windows float as before, and Super+Space shares the screen: changing how everybody's desktop starts is a decision for its author |
| A folder tree in Files, a separate settings panel, text read aloud | Not needed by the rest, so they wait until someone asks |

**Judged not worth building:** splitting a small model over machines, a spin-or-park policy for helper cores, a bigger kernel heap for models, and AVX-512 before there is hardware to test it on.

## The checklist

Each step needs the one before:

- [x] **User mode:** Windows console programs run in ring 3, cut off from the kernel.
- [x] **Many agents:** up to 32 AI agents share one copy of a model, each pass moving all of them forward.
- [ ] **Faster than Linux on one chat:** IronMind answers at 38.8 tokens/s against 41.1 for Linux in the same virtual machine, and loads in 0.33 s against 0.30 with the file in memory, or 0.97 from disk. Goal: clearly ahead, in repeated runs. What has been ruled out is listed [under the race](benchmarks.md#a-language-model-qwen25-coder-05b).
- [x] **Programs:** every job is a program in user mode: `train`, `infer`, `bench`, `chat`, `hog` and `spin`, on system calls from the `rt` crate. A program can share its work with the other cores, which visit it in ring 3 on their own stacks; a part that runs over 10 s, faults or calls the kernel ends the job.
- [x] **More Windows:** thread-local storage, heap, virtual memory and files, then the C runtime: a user-mode stand-in for ucrtbase, vcruntime140 and msvcrt that IronMind lays out beside every Windows program, and the 47 kernel32 functions MSVC's static C runtime needs. C programs built by MSVC with `/MD` and `/MT` pass the tests. Next: exceptions, and a MinGW-built test.
- [x] **Network:** a virtio driver for virtual machines, TCP/IP (smoltcp), DHCP, DNS, and HTTP downloads with `get`. Next: HTTPS.
- [x] **Teams:** machines find each other, run commands for each other and answer each other's questions. Next: copying files between them, and jobs that span several machines.
- [x] **Packages:** `iron add`, `update`, `back` and `remove`, signed, with the rights each app asks for. There is no public list of packages yet.
- [x] **Tasks on all processor cores:** jobs, shell sessions and user-mode programs run on every core, each core with its own timer, TSS and idle task, and spinlocks in place of turning interrupts off. Measured in QEMU (TCG, 4 cores): two `run spin` jobs each get 1.00 of a core, from the CPU column of `ps` against `uptime` over 6 seconds (with 1 core: 0.31 each, the desktop takes the rest). The math helpers now work only on cores that have no task.
- [ ] **Real PCs:** partitions, HD Audio, an installer, and more of USB (keyboards and mice work already; hubs, hot-plug and USB disks do not yet).
- [ ] **GPUs**, with [nvdriver](https://github.com/nvdriver/nvdriver) in a tiny Linux of our own, in [five steps](architecture.md#gpus-the-plan): try it, shrink the Linux, build the queue, start it from IronMind, tune it. The same virtual machine support would also let IronMind run a licensed Windows for Office.
- [ ] **Other machines:** an ARM64 build, for ARM PCs and Apple Silicon Macs.
- [ ] **Rattle:** convert the code base to Rattle, the verified Rust dialect, once it can build for bare metal (today it targets x86-64 Linux only).

## What does not work yet

- Network only through the virtio card that virtual machines have, and only `http://` (no HTTPS yet). USB keyboards and mice work when plugged in at boot, but not through hubs; other USB devices do not. Sound only on AC97 cards, which virtual machines have and current PCs do not.
- One NVMe disk, used whole, without partitions. Windows and Linux cannot read it directly; use `disk.sh`.
- No GPU yet; see [the plan](architecture.md#gpus-the-plan).
- Up to 8 processor cores are used. A program's shared work runs on every core that has no task of its own; only one program at a time can share its work, and the others then use their own core.
- Windows programs: console programs, with 93 kernel32 functions (output, files, heap, virtual memory, thread-local storage, time, code pages, start-up) and a C runtime of 81 functions that stands in for ucrtbase, vcruntime140 and msvcrt (printf, memory, strings, `qsort`, files, `atexit`). Tested with C programs built by MSVC, with the C runtime in DLLs (`/MD`) and inside the program (`/MT`). MinGW programs import the same names from msvcrt, but none has been tested yet. Not there yet: exceptions (a program that throws one ends), wide-character stdio, locales, threads. Word, PowerPoint and other programs with windows need a real Windows in a virtual machine, which IronMind cannot host yet.
- Every job runs in user mode, the language model too, cut off from kernel memory. A job's memory budget shows as used from its start, because its program gets the whole budget as its heap.
- Chat models: Qwen2 and Qwen2.5 only, one at a time, up to 2048 tokens per conversation. They need a processor with AVX2 to be fast.
- A command that several machines run gives each its own copy of the work; nothing splits one job over them.
- The shell has no background jobs (`&`), no `case` and no `awk`. `cp` handles files up to 32 MB.
- Rights are owner and everyone else; there are no groups yet, and the desktop has no sign-in screen.
- Keyboards: US and Arabic. Fonts cover Latin, Greek, Cyrillic and Arabic.
- Tested only in QEMU. Do not install it on a real PC.
