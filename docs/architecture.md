# Architecture

[← Back to IronMind](../README.md)

IronMind is a single-address-space kernel with one deliberate exception: native programs run in ring 3. Everything that touches hardware lives in `kernel/`. Everything else is a plain Rust crate with no hardware access, so it is tested on Linux with `cargo test` and runs the same there.

<p align="center"><img src="../diagrams/architecture.svg" alt="IronMind architecture: what you run, crates without hardware access, the kernel, drivers, hardware" width="900"></p>

| Part | Lines of Rust | What it does |
|---|---|---|
| `kernel/` | 9,300 | Boot, memory, interrupts, tasks, user mode, processor cores, drivers, network |
| `ui/` | 6,900 | Drawing, fonts, windows, every desktop app, Arabic shaping |
| `sh/` | 6,600 | The shell language and its 130 commands |
| `team/` | 460 | How machines find and trust each other: greetings, encryption |
| `llm/` | 4,600 | GGUF files, tokenizer, transformer, AVX2 assembly |
| `fs/` | 1,600 | Crash-safe file system with checksums and rights |
| `ai/`, `wasm/`, `pe/`, `bench/` | 2,600 | Job admission and tensors, WebAssembly, Windows programs, benchmarks |
| `rt/`, `programs/` | 1,900 | The programs that run in user mode, and what they are built on |

## From power on to the desktop

<p align="center"><img src="../diagrams/boot.svg" alt="Boot in ten steps, from UEFI firmware to the desktop in about one second" width="900"></p>

## Tasks and jobs

Every core runs tasks from one shared table; a core picks the next ready task that no other core is running. A core with no task joins in on matrix math that a task shares. Kernel tasks always run first. Jobs and shell sessions take turns in slices, by priority. A job enters only when its whole budget fits in free memory, so a running job never waits for memory.

<p align="center"><img src="../diagrams/jobs.svg" alt="An AI job: queued, running when its budget fits, then done, failed or stopped, and its memory comes back in one step" width="900"></p>

## Memory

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

## A language model answering

<p align="center"><img src="../diagrams/model.svg" alt="Loading a model in 0.36 s, then each token: 24 layers, a vocabulary guess, 2,048 exact rows, sampling, with drafts" width="900"></p>

## A Windows program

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

## GPUs: the plan

NVIDIA's driver exists only for Linux and Windows, and CUDA does not run on other kernels. IronMind's answer is to keep the vendor's driver and put a wall around it.

<p align="center"><img src="../diagrams/gpu.svg" alt="GPU plan: IronMind jobs send whole steps to a GPU queue, a small Linux VM runs the NVIDIA driver, the GPU is passed through" width="900"></p>

Jobs send whole steps through shared memory, IronMind keeps each job's GPU memory budget and place in the queue, and a crash in the driver takes down only its virtual machine. This is planned, not built.

## Folders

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
