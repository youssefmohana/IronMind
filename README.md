<p align="center"><img src="docs/assets/banner.png" alt="IronMind: an operating system for AI and security work, on its own kernel, written in Rust. By Youssef A. Mehanna"></p>

<h3 align="center">An operating system for AI engineers, from the kernel up, in Rust.</h3>

<p align="center">
<b><a href="docs/getting-started.md">Get started</a></b> ·
<b><a href="#architecture">Architecture</a></b> ·
<b><a href="#benchmarks-ironmind-against-linux">Benchmarks</a></b> ·
<b><a href="docs/models.md">Language models</a></b> ·
<b><a href="docs/teams.md">Teams</a></b> ·
<b><a href="docs/windows.md">Windows programs</a></b> ·
<b><a href="docs/arabic.md">العربية</a></b> ·
<b><a href="#next-steps">Roadmap</a></b> ·
<b><a href="#join-in">Join in</a></b> ·
<b><a href="#credits">Credits</a></b> ·
<b><a href="#license">License</a></b>
</p>

<p align="center">
<img src="https://img.shields.io/badge/kernel-own%2C%20in%20Rust-F47B3C?style=flat-square" alt="Kernel: its own, in Rust">
<img src="https://img.shields.io/badge/boots-UEFI%20x86--64-3FE0F0?style=flat-square" alt="Boots on UEFI x86-64">
<img src="https://img.shields.io/badge/8%20AI%20agents-101%20tok%2Fs-A48BFF?style=flat-square" alt="8 AI agents at once: 101 tokens per second">
<img src="https://img.shields.io/badge/tests-boots%20%2B%2061%20system%20checks-3CC8B4?style=flat-square" alt="Tests: boots and passes 61 system checks">
<img src="https://img.shields.io/badge/version-0.6-8D93A8?style=flat-square" alt="Version 0.6">
<img src="https://img.shields.io/badge/license-MIT%20or%20Apache%202.0-8D93A8?style=flat-square" alt="License: MIT or Apache 2.0">
<img src="https://img.shields.io/badge/roadmap-6%20of%2012%20done-F2C14E?style=flat-square" alt="Roadmap: 6 of 12 steps done">
<img src="https://img.shields.io/badge/contributions-welcome-3CC8B4?style=flat-square" alt="Contributions welcome">
<img src="https://img.shields.io/badge/made%20in-Egypt-CE1126?style=flat-square" alt="Made in Egypt">
</p>

![The IronMind desktop: glossy 3D spheres in orange, blue, violet and white floating in soft light over a dark gradient, the clock, the reactor-style system core, a card for a finished job, and the dock](screenshots/desktop.png)

> [!IMPORTANT]
> **IronMind is young.** It boots, runs its desktop, trains networks, chats with a language model and runs simple Windows programs, all on its own kernel. It has only been tested in virtual machines (QEMU, with and without KVM). Do not install it on a PC you depend on.

IronMind boots from UEFI straight into its own kernel, with no Linux or Windows underneath. Everything above the firmware is about 33,000 lines of Rust written for it: the scheduler, memory, drivers, file system, shell, desktop and a language-model engine. Every AI job gets its own memory budget and a place in the queue. Native programs run walled off in the processor's user mode. Untrusted apps run as WebAssembly by default.

*Why the name:* iron is what rust is made of, and the mind is the AI it runs. The logo is an iron core with a signal running through it. The crates are still called `rustos`.

## Three ways to try it

| | How | You get |
|---|---|---|
| **In a window** | `wsl -e bash -l ./run.sh` from Windows, or `./run.sh` on Linux | IronMind in QEMU, with the desktop and sound, at 1920 by 1080; `SCREEN=2560x1440 ./run.sh` for another size |
| **In the browser** | `wsl -e bash -l ./demo.sh [folder with .gguf models]` and open <http://localhost:8080/vnc.html?autoconnect=1&resize=scale> | QEMU and noVNC in Docker, with KVM when the computer has it |
| **As a team** | `./swarm.sh 4`, or `./swarm.sh 4 desktop` | Several light machines that find each other and share work |

Every step, the disk tool and the tests are in **[Getting started](docs/getting-started.md)**.

## Many machines, one team

The same source builds two systems: the full desktop, and a **node** without one. Machines with the same key find each other by themselves and work as agents:

<p align="center"><img src="diagrams/team.svg" alt="A team: a desktop sends commands to three nodes, encrypted, and all machines greet each other every second; one node has a language model and answers for all" width="900"></p>

```
ironmind> tell all run train --mem 8M --wait
iron-4d02: done: loss 0.047, 255/256 correct, 3586 ms
iron-4d03: done: loss 0.047, 255/256 correct, 3592 ms
```

| | Desktop | Node |
|---|---|---|
| The whole system, one file | 4.1 MB | **2.8 MB** |
| Memory it boots with | 512 MB | **96 MB** |
| Needs a disk | no, but keeps files with one | no |
| For | working at the screen | working for the others |

`tell any` picks the machine with the most time, `ask` goes to one that has a language model loaded, and the desktop shows them all live. Commands travel encrypted and run as `guest`. With 12 machines in QEMU, a command on the other 11 answers in about 0.1 s.

![The desktop with a team of machines: each one's name and load under the clock, and the number of agents in the top bar](screenshots/14-team.png)

How it works, and what it does not protect against, is in **[Teams of machines](docs/teams.md)**.

## How it compares

Same laptop, same Rust code on both sides, medians of several runs. Details are in [Benchmarks](#benchmarks-ironmind-against-linux).

<p align="center"><img src="bench/dashboard.svg" alt="IronMind against Linux: 101.5 tokens/s with 8 agents at once against 43.0, 419 GFLOPS against 362, 36.7 tokens/s in one chat against 40.4, every answer checked" width="900"></p>

| | **IronMind 0.6** | Ubuntu Linux (WSL2) | Windows 11 |
|---|---|---|---|
| Kernel | Its own, Rust | Linux, C | NT, C and C++ |
| One chat next to 4 busy programs | **40.5 tokens/s** | 21.8 tokens/s, 40.3 with `nice` | not measured ¹ |
| 8 AI agents at once, same model | **101.5 tokens/s** | 43.0 tokens/s, a process each | not measured ¹ |
| f32 matrix product, all cores | **419 GFLOPS** | 362 GFLOPS | not measured ¹ |
| ChaCha20 encryption | **19.8 GB/s** | 18.9 GB/s | not measured ¹ |
| One chat, Qwen2.5-Coder 0.5B | 36.7 tokens/s | **40.4 tokens/s**, in the same virtual machine | not measured ¹ |
| Load a 0.5B language model from disk | **0.36 s** | 0.52 s, or 0.29 s with the file already in memory | not measured ¹ |
| Memory budget for each AI job | Built in, always on | cgroups, set up by hand | Job objects, set up by hand |
| A job over budget | Stopped alone, all memory back | OOM killer picks a process | Allocation fails |
| Untrusted apps | WebAssembly sandbox, by default | Containers, by hand | AppContainer, for store apps |
| Model pinning | SHA-256 checked while loading | By hand | By hand |

¹ Windows needs the same benchmark built as a Windows program. This laptop's Smart App Control blocks unsigned programs, including Rust's own build scripts, and Windows 11 cannot turn it back on once it is off. So these stay unmeasured until the benchmark has a signed build.

IronMind wins where many agents share one model, where a chat shares the PC with busy programs, and on matrix products, and is level on most of the other tests. Linux still wins on a single chat with the PC to itself. Both sides run the same math code, so every engine speed-up helps Linux too.

## What's in it

<table>
<tr><td width="50%">

**For AI work**
- Several machines work as one team: `tell all run train` trains on all of them at once
- Chat with GGUF models (Qwen2 and Qwen2.5) in a window or the shell, with answers that appear as they are written
- Train neural networks and watch them learn in Neural Lab
- `run bench`: AI and security speed tests, the same code as on Linux
- Every job has a memory budget and a priority, and waits in a queue when memory is short

</td><td>

**For security work**
- Memory-safe Rust from the boot code to the apps
- Users, salted and stretched passwords, file rights checked on every operation
- A file system that survives power cuts and detects damaged files with CRC-32
- WebAssembly apps in a sandbox that is attacked in its tests: reads outside memory, endless recursion, a 160 MB table in a 1 MB app, a 64 MB write, foreign imports and bad host pointers all fail cleanly; Windows programs in user mode on their own pages, with thread-local storage, heap, virtual memory and files
- Programs in Rust with IronMind system calls (the `rt` crate), in user mode
- Network on virtual machines: TCP/IP, DHCP, DNS, and downloads with `get http://...`

</td></tr>
<tr><td>

**For everyday work**
- A simple 3D desktop: glossy spheres floating in soft light, each shaded with a highlight and a cool rim. It is drawn once at start, in about 90 ms, so it costs nothing afterwards
- A reactor-style system core with live gauges, glass windows, a dock, a launcher, notifications and window snapping
- Drawn at the screen's own resolution, up to 4K; a status update redraws in about 1.6 ms
- Terminal, Files, Editor, Monitor, Calculator, Clock and Music
- A shell with 130 commands, pipes, scripts and Tab completion

</td><td>

**For Arabic developers**
- Arabic letters that join and lines that read right to left
- An Arabic keyboard, switched with Alt+Shift
- The desktop in Arabic, with Egyptian month names and the Hijri date

</td></tr>
</table>

<details>
<summary><b>More screens</b></summary>

| | |
|---|---|
| ![The shell running neofetch, with a card for a finished training job](screenshots/shell.png) | ![Chat answering a question with a language model](screenshots/9-chat.png) |
| ![Neural Lab after training](screenshots/3-trained.png) | ![The Benchmark app](screenshots/benchmark.png) |
| ![Files and Editor](screenshots/4-editor.png) | ![Music playing](screenshots/7-music.png) |
| ![The terminal in Arabic](screenshots/arabic-terminal.png) | ![The launcher in Arabic](screenshots/arabic-menu.png) |
| ![The launcher: a search box, every app, and the power buttons](screenshots/launcher.png) | ![The desktop at 1920 by 1080](screenshots/desktop-1080p.png) |

</details>

## Architecture

IronMind is a single-address-space kernel with one deliberate exception: native programs run in ring 3. Everything that touches hardware lives in `kernel/`. Everything else is a plain Rust crate with no hardware access, so it is tested on Linux with `cargo test` and runs the same there.

<p align="center"><img src="diagrams/architecture.svg" alt="IronMind architecture: what you run, crates without hardware access, the kernel, drivers, hardware" width="900"></p>

| Part | Lines of Rust | What it does |
|---|---|---|
| `kernel/` | 9,200 | Boot, memory, interrupts, tasks, user mode, processor cores, drivers, network |
| `ui/` | 6,900 | Drawing, fonts, windows, every desktop app, Arabic shaping |
| `sh/` | 6,500 | The shell language and its 130 commands |
| `team/` | 460 | How machines find and trust each other: greetings, encryption |
| `llm/` | 4,300 | GGUF files, tokenizer, transformer, AVX2 assembly |
| `fs/` | 1,600 | Crash-safe file system with checksums and rights |
| `ai/`, `wasm/`, `pe/`, `bench/` | 2,200 | Job admission and tensors, WebAssembly, Windows programs, benchmarks |
| `rt/`, `programs/` | 1,900 | The programs that run in user mode, and what they are built on |

### From power on to the desktop

<p align="center"><img src="diagrams/boot.svg" alt="Boot in ten steps, from UEFI firmware to the desktop in about one second" width="900"></p>

### Tasks and jobs

Every core runs tasks from one shared table; a core picks the next ready task that no other core is running. A core with no task joins in on matrix math that a task shares. Kernel tasks always run first. Jobs and shell sessions take turns in slices, by priority. A job enters only when its whole budget fits in free memory, so a running job never waits for memory.

<p align="center"><img src="diagrams/jobs.svg" alt="An AI job: queued, running when its budget fits, then done, failed or stopped, and its memory comes back in one step" width="900"></p>

### Memory

| Region | Who uses it | Limit |
|---|---|---|
| Kernel heap | Drivers, file system, scheduler, the desktop's four screen buffers | 1/64 of the PC's memory (32 to 256 MB, from 8 in a node), plus the screen buffers |
| Session arenas | Each shell, so a crash restarts only that shell | 3 shells, 2 in a node, each 1/32 of the PC's memory (48 to 512 MB, from 6 in a node) |
| AI job pool | One arena per job, opened at its budget and closed in one step when it ends | Everything else, from up to 8 separate blocks of free memory |
| Model weights | Allocated inside the chat job's arena, in 1 GB pages | Counted in its budget |

Nothing is sized for one machine: IronMind reads the firmware's memory map at boot and sizes everything from it. Measured in QEMU:

| PC memory | Kernel heap | Each shell | AI job pool | Largest single job | Jobs at once |
|---|---|---|---|---|---|
| 512 MB | 47 MB | 48 MB | 256 MB | 232 MB | 8 |
| 1 GB | 47 MB | 48 MB | 768 MB | 744 MB | 24 |
| 2 GB | 47 MB | 62 MB | 1749 MB | 1725 MB | 54 |
| 4 GB | 78 MB | 126 MB | 3578 MB, across several blocks | 1501 MB | 56 |

Jobs that may run at once grow with the pool too: one per 32 MB, from 8 to 56. The task, job and program tables are sized from that number at boot.

The kernel heap includes the desktop's four screen buffers, 16 bytes a pixel: 15 MB at 1280 by 800, where the table was measured, and 32 MB at 1920 by 1080, where `./run.sh` starts. The `mem` command shows these numbers on any PC.

### A language model answering

<p align="center"><img src="diagrams/model.svg" alt="Loading a model in 0.36 s, then each token: 24 layers, a vocabulary guess, 2,048 exact rows, sampling, with drafts" width="900"></p>

### A Windows program

```mermaid
%%{init: {"theme": "dark"}}%%
sequenceDiagram
    participant S as Shell
    participant J as Job
    participant P as pe crate
    participant K as Kernel
    participant X as hello.exe, ring 3
    S->>J: app hello.exe
    J->>P: check headers, lay out, relocate
    P-->>J: imports point at 16-byte calls
    J->>K: open the program's pages to ring 3
    J->>X: iretq to its entry
    X->>K: int 36: WriteFile(stdout, text)
    K-->>X: checks the address, writes, returns TRUE
    X->>K: int 36: ExitProcess(0)
    K->>K: job done, pages closed, memory back
    Note over X,K: Reading kernel memory or cli and hlt is a fault: only this job ends
```

### GPUs: the plan

NVIDIA's driver exists only for Linux and Windows, and CUDA does not run on other kernels. IronMind's answer is to keep the vendor's driver and put a wall around it.

<p align="center"><img src="diagrams/gpu.svg" alt="GPU plan: IronMind jobs send whole steps to a GPU queue, a small Linux VM runs the NVIDIA driver, the GPU is passed through" width="900"></p>

Jobs send whole steps through shared memory, IronMind keeps each job's GPU memory budget and place in the queue, and a crash in the driver takes down only its virtual machine. This is planned, not built.

## Benchmarks: IronMind against Linux

![The Benchmark app](screenshots/benchmark.png)

One laptop, an Intel i7-9750H with 6 cores and 12 threads. Both sides run the same Rust code, so the numbers compare the operating systems rather than the programs. IronMind runs with KVM inside Docker inside WSL2, which is two layers of virtualization. Linux is Ubuntu in WSL2, with one. Runs vary by about 10%, more when Windows is busy.

### AI and security, `run bench`

Six tests, 12 cores, medians of six runs. [`tools/suite.py`](tools/suite.py) alternates between the two and pauses IronMind's virtual machine while Linux is measured, since a running one takes processor time from it:

| Area | Test | IronMind | Linux | IronMind ÷ Linux | IronMind before round 9, same day |
|---|---|---|---|---|---|
| AI | f32 matrix product | **419.1** GFLOPS | 362.1 GFLOPS | 1.16 | 38.3 |
| AI | LLM int8 weights streamed | **14.5** GB/s | 14.1 GB/s | 1.03 | 11.8 |
| AI | memory read | 16.2 GB/s | **16.3** GB/s | 1.00 | 14.6 |
| Security | SHA-256 hashing | **1,224.9** MB/s | 1,199.8 MB/s | 1.02 | 825 |
| Security | ChaCha20 encryption | **19,845.9** MB/s | 18,894.7 MB/s | 1.05 | 1,788 |
| Security | CRC-32 integrity | 113.2 GB/s | **126.1** GB/s | 0.90 | 63.2 |

Round 9 changed the matrix product, SHA-256 and ChaCha20. The other three run the same code as before, so their differences show how much this laptop varies.

```text
f32 matrix product         IronMind ████████████████████████████  419.1 GFLOPS
                           Linux    ████████████████████████      362.1 GFLOPS
LLM int8 weights streamed  IronMind ████████████████████████████  14.5 GB/s
                           Linux    ███████████████████████████   14.1 GB/s
memory read                IronMind ████████████████████████████  16.2 GB/s
                           Linux    ████████████████████████████  16.3 GB/s
SHA-256 hashing            IronMind ████████████████████████████  1,224.9 MB/s
                           Linux    ███████████████████████████   1,199.8 MB/s
ChaCha20 encryption        IronMind ████████████████████████████  19,845.9 MB/s
                           Linux    ███████████████████████████   18,894.7 MB/s
CRC-32 integrity           IronMind █████████████████████████     113.2 GB/s
                           Linux    ████████████████████████████  126.1 GB/s
```

IronMind is ahead on matrix products and behind on CRC-32. The other four differ by no more than this laptop's noise. How it keeps up:

- IronMind has no hardware floating point outside its assembly, because the kernel is compiled for software floats. Every hot loop here is AVX2 assembly or integer code, so nothing falls back to slow software floats.
- Helper cores spin a few milliseconds between pieces of work and only then sleep. Under virtualization a wake-up costs a lot, so this keeps them cheap.
- Small array shifts and copies become calls to `memmove` without SSE. SHA-256 was 9 times slower than on Linux until its rounds were rewritten with named variables (round 4 below).

Run the same tests on any Linux, macOS or Windows machine with Rust:

    cargo run --release -p bench --example suite        # THREADS=n to choose the cores

In IronMind, type `run bench --mem 256M`, or open the Benchmark app in the dock and press **Run benchmark**. Without `--mem` a job gets 16 MB, small enough to fit in the processor's cache, so the two memory tests then say `cache read` instead of measuring memory.

### A language model: Qwen2.5-Coder 0.5B

[`tools/race.py`](tools/race.py) asks three questions in one conversation, four runs each, medians. Each round starts with a different system, with a pause between runs, so none always gets the hottest processor. The third contestant is the kernel WSL2 runs on, booted in the same QEMU with KVM as IronMind. All three gave the same answers in every run:

| 8 cores | Loading | First word | Answers |
|---|---|---|---|
| Linux in WSL2 | 0.30 s | **0.08 s** | 36.6 tokens/s |
| Linux in the same virtual machine as IronMind | **0.29 s** | 0.09 s | **40.4** tokens/s |
| The same, reading the model from a virtual disk as IronMind does | 0.52 s | 0.09 s | 39.9 tokens/s |
| IronMind, chat in user mode, with the desktop | 0.36 s | 0.10 s | 36.7 tokens/s |

**Linux wins this one by 9%.** An earlier race the same day had 3% between them. The first two rows have the model in memory before they start; IronMind reads it from its disk and checks every byte.

**Next to other work, IronMind wins.** [`tools/mixed.py`](tools/mixed.py) asks one chat a question alone, then again with 4 programs that keep processor cores busy. Medians of three runs:

| 8 cores | Alone | Next to 4 busy programs | Kept |
|---|---|---|---|
| IronMind | 42.8 tokens/s | **40.5 tokens/s** | **95%** |
| Linux in WSL2 | **44.4 tokens/s** | 21.8 tokens/s | 49% |
| Linux in WSL2, the 4 programs at `nice` 19 | | 40.3 tokens/s | 91% |

Part of Linux's loss comes from the engine: its threads there spin while they wait for each other, and lose their turn to the busy programs.

One cause of slow answers is found and fixed. A helper core that got the chat while it slept went on counting as asleep, so every matrix product sent all cores a wake-up, and in some answers the virtual machine spent half a core on those. What the search has ruled out, each measured: the desktop (no change with no screen at all), the virtual devices (no change with only a disk and a serial port), 4 KB pages (878 of 881 MB of the chat's memory is in 2 MB pages, and the host backs all of it with 2 MB pages), and the cost of sharing work (waiting for helper cores is 5 to 6% of an answer). A slow answer is slower everywhere, single-core code included. One idea was tried and dropped: core 0 joining the shared work as well. It gave every share all 7 other cores, but answers came out slower, 36.0 against 38.7 tokens/s over 12 answers each, old and new kernels alternating. A profile of each step inside both virtual machines found the same cycles spent in the model, 4.2 s against 4.4 s for the same answers, and under 20 ms outside it. Keeping the helper cores inside the program between products was also tried and dropped: 8 agents then fell from about 110 to 60 tokens/s in some runs. Help with this one is welcome, see [Join in](#join-in).

### Many agents at once

Agent systems run several conversations against one model at the same time. With `agents 8`, IronMind keeps one copy of the weights and gives each agent its own memory of its conversation. Each pass over the weights then moves up to 8 agents on by a token, so the weights are read once for all of them, where 8 separate programs read them 8 times. [`tools/agents.py`](tools/agents.py) runs the same agents three ways, medians of three rounds:

| Agents | Linux, one process each | Linux, one process for all | IronMind, `agents` |
|---|---|---|---|
| 1 | **25.5 tokens/s** | 20.6 tokens/s | 20.3 tokens/s |
| 4 | 41.8 tokens/s, all done after 3.3 s | 53.9 tokens/s, 2.5 s | **55.1 tokens/s, 2.4 s** |
| 8 | 43.0 tokens/s, all done after 8.2 s | 97.0 tokens/s, 3.6 s | **101.5 tokens/s, 3.4 s** |

Tokens per second count every agent's answer together. Each agent asks one of the three questions above, with the same seed everywhere.

**It is also a test.** For each agent, an FNV-1a checksum of its answer must match in all three setups, and it must match the question asked alone. All answers matched byte for byte, IronMind against Linux included. The engine's own test, `agents_answer_as_if_each_asked_alone`, checks the same for 11 agents in groups, with and without sampling.

Linux gets the same gain when one process uses the engine's `ask_all`, as the middle column shows. The difference is what each system does by default: on IronMind every chat goes through the one model job, while on Linux each agent is usually a program of its own. The 1-agent row is a single answer of 7 tokens, so mostly the time to read the question.

A chat's memory is sized to the PC, and agents now split it between them. Before, `agents 8` in a chat with a long memory asked for eight times as much and ended the model.

<details>
<summary><b>How IronMind got faster, round by round</b></summary>

**Round 10: loading in half the time, and no more storms of wake-ups.** Both fixes are in IronMind itself, not in the engine:

- **Sleeping cores** are now a bit per core, cleared as soon as the core gets a task. See the race above.
- **Clearing memory.** A job's memory is cleared on every core, and a program no longer clears again what it got clean. Loading went from 0.7 s to 0.36 s.

**Round 9: agents about twice as fast, matrix products 11 times.** All of it is in the shared engine, so Linux gains the same:

- **Weights unpacked once for all agents.** The kernels for packed weights unpacked every weight again for each of the 8 tokens in a pass. They now keep 256 unpacked weights in registers and run all 8 tokens past them. The sums are the same to the bit.
- **Prompts read together.** Agents' prompts start the same way. That start is read once and copied, and the rest of all prompts share passes.
- **Attention and the vocabulary's shortlist** now run on one core per token instead of one core for all.
- **Matrix product:** 6 rows by 16 columns at a time, with the 96 sums in registers, instead of a row at a time through memory. The same results to the bit.
- **ChaCha20:** eight blocks at once with AVX2, 11 times as fast. **SHA-256:** rounds unrolled, with the BMI2 rotations where the processor has them, about 30% faster on one core.

On Linux, old and new engines alternating with 8 agents: 53 to 62 tokens/s before, 111 to 118 after, with the same answers. One chat stays as it was: it waits for memory, not for the processor.

**Round 8: Q6_K and Q4_K as the file packs them, 10% faster again.** Each token now reads about 293 MB, down from 317:

- **Q6_K, now exact.** Half the layers' down matrices used to be rounded to 8 bits plus a factor per 32, 9 bits a weight. They now keep the file's 6-bit values: the low 4 bits in the usual layout and the top 2 bits beside them, a scale per 16 weights and a factor per 256, 6.6 bits a weight. A new kernel works out `scale · (q − 32) · x` per 16 weights with integer instructions only, then applies the factor once per 256 weights. These weights are now exactly what the file says, so answers changed slightly, toward the model as published.
- **Q4_K's factors from the file's bytes.** Each block of 32 kept its factor `d · level` and offset `dmin · min` as two 4-byte floats. It now keeps the 6-bit level and min as a byte each, with `d` and `dmin` once per 256 weights, and the kernel multiplies them as it reads: 4.75 bits a weight instead of 6. It's the same multiplication the loader did, so the answers came out bit for bit the same.

Old and new builds alternating on this laptop, the same engine on Linux: 40 to 43 tokens/s before and 44 to 48 after, in the runs the laptop left alone. All 20 coding questions again gave byte-for-byte the same answers as with every vocabulary row exact.

**Round 7: answers 15% faster, from fewer bytes per token.** Answers spend 94% of their time reading weights, and the engine already read them at 13 of the laptop's 16.4 GB/s. So this round reads fewer bytes, without changing a single weight: about 317 MB per token instead of 375.

- **The vocabulary's first guess from 2 bits.** A third copy of the vocabulary keeps only the top 2 bits of each weight: 34 MB more memory. The guess `factor · (64 t − 96.5)` reads a quarter of the bytes. The 2,048 best guesses, up from 256, then get their exact score on every core. Over 161 tokens of answers, the guess ranked the 40 most likely tokens among its top 426, so 2,048 leaves a margin of nearly 5. A worst-case bound per row was tried as a proof and kept nearly every row, so this stays measured, not proven.
- **Factors as half floats.** Q4_0, Q5_0 and Q8_0 keep each block's factor as a 2-byte half float in the file. The engine widened them to 4-byte floats. It now keeps the file's own bits, and the assembly widens them with `vcvtph2ps` as it reads them. That's 2 bytes less per 32 weights, exact by construction. Q4_K's factors are products and stay 4 bytes.

The same engine on Linux, 8 threads, with the old and new builds run alternately on this laptop: 36 to 39 tokens/s before and 41 to 44 after, in the runs the laptop left alone. Every run gave the same answers. On 20 coding questions, all 20 answers came out byte for byte the same as with every vocabulary row scored exactly (`SHORTLIST=0`), 14 KB of text.

**Round 6: loading four times faster.** Measured inside IronMind, loading spent its time on one core while the others waited. Each fix keeps every weight the same, and the answers to the test questions stayed byte for byte the same:

- **Checksum:** every file read is checked with CRC-32. It now folds 64 bytes a step with carry-less multiplication (PCLMULQDQ, the method zlib and Linux use) instead of tables: 0.20 s became 0.03 s.
- **Order of factors:** a second pass put each matrix's factors in the order the assembly reads them, on one core. Conversion now writes them in that order directly, on every core: 0.23 s saved.
- **Clearing memory:** about 400 MB of new matrices were filled with zeros, then overwritten. They are now left as they are until converted, which fills every value: 0.17 s saved. The two 1 MB read buffers are kept from one matrix to the next.
- **Q6_K:** one integer division per weight became a multiplication by a rounded-up inverse, exact for every value Q6_K can hold (checked for every divisor). The vocabulary split now runs without bounds checks. On one core, the two formats went from 1.1 s to 0.67 s.

Linux gains from the last three as well, since it runs the same engine.

**Answers:** IronMind keeps the model in 1 GB pages, and the host backs its memory with 2 MB pages, so the nested virtual machine costs little. Both systems read about 375 MB of weights per token from memory, close to what this laptop's memory delivers, so neither can go much faster without reading fewer bytes.

**Bytes per token, the limit on both systems.** Every token reads the weights from memory, at 15 to 17 GB/s on this laptop. Round 5 cuts what it reads from 556 MB to about 375 MB, without changing a single weight:

| Weights | In the file | Round 4 | Round 5 | Rounds 7 and 8 |
|---|---|---|---|---|
| q, k, output, gate, up, half of v | Q5_0, 5.5 bits | 9 bits | 6 bits, packed as in the file | 5.5 bits, factors as half floats |
| down, half the layers | Q4_K, 4.5 bits | 9 bits, rounded | 6 bits, now exact | 4.75 bits |
| down, other half | Q6_K, 6.6 bits | 9 bits, rounded | 9 bits, rounded | 6.6 bits, now exact |
| vocabulary, 151,936 × 896 | Q8_0, 8.5 bits | 9 bits, 153 MB | 5 bits for a guess, 85 MB, then 256 rows exact | 2.5 bits for a guess, 42 MB, then 2,048 rows exact |

- **Packed weights.** A block of 32 weights is `factor × q − offset`, with q in 4 bits, plus a fifth bit for Q5_0. A row times a vector is `Σ x_scale · (factor · Σ q·x − offset · Σ x)`, and the sums Σx are worked out once per vector, not once per row. The assembly unpacks the 4-bit values with two AND instructions and multiplies them with `vpmaddubsw`, 64 values at a time.
- **The vocabulary in halves.** Each 8-bit weight is exactly `16 h + l`, with h and l of 4 bits each, kept in two separate planes. The high halves alone estimate every token's score: `factor · (16 Σ h·x + 7.5 Σ x)`. That reads half the bytes, and its error is at most 7.5 × factor × Σ|x| per block. The 256 best guesses then get their exact score from both halves, and every other token scores −∞. Answers use the 20 most likely tokens. Over 20 coding questions, the guess always ranked the 40 most likely among its top 80, so 256 leaves a wide margin. The answers to all 20 came out byte for byte the same as with every row exact, about 16 KB of text. This is measured, not proven: if answers ever differ, the margin can be raised. Round 7 takes the same idea down to 2 bits.

Earlier rounds, all still in place:

1. **Disk:** NVMe reads go straight into the model's memory, 8 commands of 512 KB per doorbell, while the other cores convert the previous megabyte. The checksum runs on every core and is combined with GF(2) arithmetic.
2. **Math:** softmax, attention and the search for the most likely tokens moved from software floats into AVX2 assembly.
3. **Cores:** helpers spin between tokens instead of sleeping. QEMU allocates the guest's memory before boot, as a real machine has it.
4. **Batches:** the question is read 8 tokens per pass over the weights, each 48 KB piece of a matrix staying in the cache for all 8, so the first word comes 4 times sooner. Drafting guesses up to 4 tokens from earlier in the conversation and checks them in the same pass, keeping answers bit for bit the same; the engine measures what an extra token costs and drafts only when it pays.

</details>

## The little things

- Cards pop up when a job ends, in green, red or orange, and go away after six seconds.
- The clock on the wallpaper greets you by the time of day, in English or Arabic.
- A pinned model (`model.gguf.sha256` next to it) is checked while it loads, so a swapped file never runs.
- A wrong password waits 2 seconds; passwords take 20,000 rounds of SHA-256.
- `kill` stops a job at any instruction, and all of its memory comes back at once.
- The shell's `while` loop runs twice as fast as bash's on the same machine.
- A mistake in a shell command restarts only that shell; the system keeps running.
- Pull the power while files are written: the file system comes back with every finished file intact.

### Keys

| Keys | Action |
|---|---|
| Windows key or Ctrl+Escape | Launcher. Type to search, arrows choose, Enter opens. Enter on anything else runs it in the terminal |
| Alt+Shift | Switch the keyboard between English and Arabic |
| Alt+Tab | Next window |
| Alt+F4 | Close the window |
| Ctrl+S | Save in Editor |
| Space, Left, Right, Up, Down | Music: play or pause, previous, next, louder, quieter |

## Documentation

| Page | What is in it |
|---|---|
| [Getting started](docs/getting-started.md) | Run it, the Docker demo, the disk tool, the tests, requirements |
| [Language models](docs/models.md) | Copying a model to the disk, chatting, KVM, pinning a model |
| [The shell, users and file rights](docs/shell.md) | The 130 commands, the shell language, users, `chmod` |
| [Teams of machines](docs/teams.md) | Several machines working together, the light build, safety |
| [Windows programs](docs/windows.md) | Running `.exe` files, how they are walled off, what is missing |
| [Council report](docs/council-report.md) | What to speed up next and why, with measurements, priorities and risks |
| [Interface and speed plan](docs/interface-and-speed-plan.md) | The next interface, with its design values and toolkit, and the road to 32 agents |
| [العربية](docs/arabic.md) | Arabic letters, right to left, the Arabic keyboard and calendar |

## Code

| Folder | Contents |
|---|---|
| `kernel/` | Boot, memory, interrupts, tasks, user mode, processor cores, drivers, shell |
| `ai/` | Job admission policy, tensors, training. No hardware access |
| `llm/` | Language models: GGUF files, tokenizer, transformer. No hardware access |
| `fs/` | File system. The design is described at the top of `src/lib.rs` |
| `sh/` | The shell and its commands. No hardware access, so it also runs on Linux |
| `team/` | How machines find and trust each other. No hardware access |
| `ui/` | Drawing, windows, apps. No hardware access |
| `pe/` | Reads and lays out Windows programs. No hardware access |
| `wasm/` | The WebAssembly app runner |
| `bench/` | The AI and security benchmark, the same code for IronMind and Linux |
| `tools/` | Fonts, icons, logo and banner, drawn by Python scripts |
| `docker/` | The browser demo |
| `aid/` | Early job runner for Linux and Windows. Unfinished and unused |

## Limits

- Network only through the virtio card that virtual machines have, and only `http://` (no HTTPS yet). USB keyboards and mice work when plugged in at boot, but not through hubs; other USB devices do not. Sound only on AC97 cards, which virtual machines have and current PCs do not.
- One NVMe disk, used whole, without partitions. Windows and Linux cannot read it directly; use `disk.sh`.
- No GPU yet; see [the plan](#gpus-the-plan).
- Up to 8 processor cores are used. A program's shared work runs on every core that has no task of its own; only one program at a time can share its work, and the others then use their own core.
- Windows programs: console programs, with 93 kernel32 functions (output, files, heap, virtual memory, thread-local storage, time, code pages, start-up) and a C runtime of 81 functions that stands in for ucrtbase, vcruntime140 and msvcrt (printf, memory, strings, `qsort`, files, `atexit`). Tested with C programs built by MSVC, with the C runtime in DLLs (`/MD`) and inside the program (`/MT`). MinGW programs import the same names from msvcrt, but none has been tested yet. Not there yet: exceptions (a program that throws one ends), wide-character stdio, locales, threads. Word, PowerPoint and other programs with windows need a real Windows in a virtual machine, which IronMind cannot host yet.
- Every job runs in user mode, the language model too, cut off from kernel memory. A job's memory budget shows as used from its start, because its program gets the whole budget as its heap.
- Chat models: Qwen2 and Qwen2.5 only, one at a time, up to 2048 tokens per conversation. They need a processor with AVX2 to be fast.
- The shell has no background jobs (`&`), no `case` and no `awk`. `cp` handles files up to 32 MB.
- Rights are owner and everyone else; there are no groups yet, and the desktop has no sign-in screen.
- Keyboards: US and Arabic. Fonts cover Latin, Greek, Cyrillic and Arabic.
- Tested only in QEMU. Do not install it on a real PC.

## Next steps

Each step needs the one before:

- [x] **User mode:** Windows console programs run in ring 3, cut off from the kernel.
- [x] **Many agents:** up to 8 AI agents share one copy of a model, each pass moving all of them forward.
- [ ] **Faster than Linux on one chat:** IronMind answers at 36.7 tokens/s against 40.4 for Linux in the same virtual machine, and loads in 0.36 s against 0.29 with the file in memory, or 0.52 from disk. Goal: clearly ahead, in repeated runs. What has been ruled out is listed [under the race](#a-language-model-qwen25-coder-05b).
- [x] **Programs:** every job is a program in user mode: `train`, `infer`, `bench`, `chat`, `hog` and `spin`, on system calls from the `rt` crate. A program can share its work with the other cores, which visit it in ring 3 on their own stacks; a part that runs over 10 s, faults or calls the kernel ends the job.
- [x] **More Windows:** thread-local storage, heap, virtual memory and files, then the C runtime: a user-mode stand-in for ucrtbase, vcruntime140 and msvcrt that IronMind lays out beside every Windows program, and the 47 kernel32 functions MSVC's static C runtime needs. C programs built by MSVC with `/MD` and `/MT` pass the tests. Next: exceptions, and a MinGW-built test.
- [x] **Network:** a virtio driver for virtual machines, TCP/IP (smoltcp), DHCP, DNS, and HTTP downloads with `get`. Next: HTTPS.
- [x] **Teams:** machines find each other, run commands for each other and answer each other's questions. Next: copying files between them, and jobs that span several machines.
- [ ] **Packages:** install, update and remove programs, like `pacman`.
- [x] **Tasks on all processor cores:** jobs, shell sessions and user-mode programs run on every core, each core with its own timer, TSS and idle task, and spinlocks in place of turning interrupts off. Measured in QEMU (TCG, 4 cores): two `run spin` jobs each get 1.00 of a core, from the CPU column of `ps` against `uptime` over 6 seconds (with 1 core: 0.31 each, the desktop takes the rest). The math helpers now work only on cores that have no task.
- [ ] **Real PCs:** partitions, HD Audio, an installer, and more of USB (keyboards and mice work already; hubs, hot-plug and USB disks do not yet).
- [ ] **GPUs**, through a driver virtual machine, as [planned above](#gpus-the-plan). The same virtual machine support would also let IronMind run a licensed Windows for Office.
- [ ] **Other machines:** an ARM64 build, for ARM PCs and Apple Silicon Macs.
- [ ] **Rattle:** convert the code base to Rattle, the verified Rust dialect, once it can build for bare metal (today it targets x86-64 Linux only).

## Join in

IronMind is built in the open, and you don't need to know kernels to help. Most of the code is plain Rust with no hardware access: the shell, the file system, the language-model engine, the desktop apps, the Windows loader. All of it builds and tests on any Linux, macOS or Windows machine with `cargo test`, no boot needed.

**Five minutes to your first run**

```sh
git clone https://github.com/youssefmohana/IronMind.git && cd IronMind
cargo test                                          # everything but the kernel
mkdir -p scratch && cargo run --release -p sh --example host scratch  # the IronMind shell
./run.sh                                            # the whole OS in QEMU (Linux or WSL)
```

**Good places to start**, each small enough for one pull request:

| Area | Idea | Where |
|---|---|---|
| Shell | `case`, background jobs with `&`, a small `awk` | `sh/` |
| Files | Groups in file rights | `fs/`, `sh/` |
| Windows | A MinGW-built test program; wide-character `wprintf` | `programs/c/`, `programs/src/crt.rs` |
| Network | HTTPS for `get` | `kernel/src/net.rs` |
| Languages | Another keyboard layout, more scripts in the fonts | `ui/`, `tools/` |
| Speed | Beat Linux in the same virtual machine, see [the race](#a-language-model-qwen25-coder-05b) | `kernel/src/smp.rs`, `llm/` |
| Docs | Translate a page in [`docs/`](docs) into your language | `docs/` |

**How to send a change**

1. Open an issue first for anything bigger than a fix, so we can agree on the shape.
2. Keep pull requests small, with a test for new logic (`cargo test`, or a check in `test.py` for the kernel).
3. Speed claims come with numbers: the command you ran, before and after, on the same machine.
4. Write for people: plain words in code comments and docs, English or Arabic.

Details are in [CONTRIBUTING.md](CONTRIBUTING.md). Found a security problem? Please report it privately to the author rather than in a public issue.

## Credits

<table>
<tr>
<td align="center" width="50%"><b>Youssef A. Mehanna</b><br><sub>Author</sub><br><br>Dreamed up IronMind, designed it, and leads its work, from the kernel to the benchmarks.</td>
<td align="center" width="50%"><b>Claude</b> (Anthropic)<br><sub>Contributor</sub><br><br>Helped with the UI and UX: the desktop, the dock, notifications and the look of the shell.</td>
</tr>
</table>

## License

IronMind is free and open source, under your choice of the [MIT license](LICENSE-MIT) or the [Apache License 2.0](LICENSE-APACHE), as most Rust projects are.

Unless you say otherwise, anything you contribute is licensed the same way, with no extra terms.

<p align="center"><sub>Made in Egypt, for developers everywhere, in English and العربية.<br>If IronMind made you smile, give it a ⭐ so more people find it.</sub></p>
