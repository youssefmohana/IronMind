# Architecture

[← Back to IronMind](../README.md)

IronMind is a single-address-space kernel with one deliberate exception: native programs run in ring 3. Everything that touches hardware lives in `kernel/`. Everything else is a plain Rust crate with no hardware access, so it is tested on Linux with `cargo test` and runs the same there.

<p align="center"><img src="../diagrams/architecture.svg" alt="IronMind architecture: what you run, crates without hardware access, the kernel, drivers, hardware" width="900"></p>

| Part | Lines of Rust | What it does |
|---|---|---|
| `kernel/` | 12,800 | Boot, memory, interrupts, tasks, user mode, processor cores, drivers, network |
| `ui/` | 11,600 | Drawing, fonts, windows, every desktop app, Arabic shaping |
| `sh/` | 7,900 | The shell language, its 140 commands, and Git |
| `team/`, `seal/` | 1,400 | How machines find and trust each other; the cryptography for that and for packages |
| `llm/` | 4,700 | GGUF files, tokenizer, transformer, AVX2 assembly |
| `fs/` | 2,000 | Crash-safe file system with checksums, rights and held changes |
| `ai/`, `wasm/`, `pe/`, `bench/` | 3,500 | Job admission and tensors, WebAssembly, Windows programs, benchmarks |
| `pack/`, `panel/`, `host/` | 1,800 | Signed packages, windows of apps, the build machine's program |
| `rt/`, `programs/` | 2,400 | The programs that run in user mode, and what they are built on |

## From power on to the desktop

<p align="center"><img src="../diagrams/boot.svg" alt="Boot in ten steps, from UEFI firmware to the desktop in about one second" width="900"></p>

## Tasks and jobs

Every core runs tasks from one shared table; a core picks the next ready task that no other core is running. A core with no task joins in on matrix math that a task shares. Kernel tasks always run first. Jobs and shell sessions take turns in slices, by priority. A job enters only when its whole budget fits in free memory, so a running job never waits for memory.

<p align="center"><img src="../diagrams/jobs.svg" alt="An AI job: queued, running when its budget fits, then done, failed or stopped, and its memory comes back in one step" width="900"></p>

## The wall around a program

A program that runs in ring 3 meets these, in this order:

| Wall | What it stops |
|---|---|
| Page tables of its own | It holds its own pages and 24 KB of the kernel: the way in and out. Reading the rest is a fault, and on processors with Meltdown there is nothing to read |
| No page is both writable and runnable | Code cannot be changed, data cannot be run |
| Every address in a call is checked against the program's memory | A call cannot be used to read or write the kernel, or the program's own code |
| SMEP and SMAP | A mistake in the kernel that follows a program's address is a fault, outside the calls that need it |
| Text is copied before it is checked | Another core of the program cannot change it in between |
| Kernel memory for each call is bounded, and the file system refuses files that would leave too little | A program cannot use up the kernel's heap |
| Caches of branches and buffers are cleared between programs | One program's branches do not steer another (IBPB, `verw`), and they do not steer the kernel (IBRS) |
| The clock moves in steps of 4,096 cycles | Attacks that listen to the cache lose their timer, though a counting loop on another core can stand in for it |
| A memory budget, and a processor budget if you set one | Only the job that goes over its memory ends; one that goes over its processor time waits |
| Jobs that slow the language model down are held back while it writes | Programs that flood the memory cannot take a chat's speed |
| Held changes | What it did to files is not real until accepted |

Most have at least one attack in [`programs/src/attack.rs`](../programs/src/attack.rs) or [`winapi.rs`](../programs/src/winapi.rs) that must fail. SMEP, SMAP and the clearing of branches and buffers have none: nobody has tried to break them here. What gets past them, or might, is in [the report](security-and-ai-benchmarks.md#4-red-team-report).

WebAssembly apps are inside one more wall, the interpreter, which gives an app only its own memory and the calls its rights allow.

**How the kernel notices who slows the model.** A model waits for memory most of the time, so a program can take its speed from another core, and no count of processor time shows it. So the kernel tries it out: beside other jobs, it now and then holds them back for about 0.2 s while the model writes. If the model gets at least 1.5 times faster, they stay held back, for 4 s at first and up to 64 s, and share a fifth of a core until the answer is over. If not, they go on, and the next try comes later each time, up to 16 s. Jobs with high priority are left alone. The logic is in [`ai/src/yielding.rs`](../ai/src/yielding.rs), with tests that run anywhere.

**One rule for kernel code:** whatever the kernel keeps after a call must be allocated inside `sched::kernel_call`. Otherwise it lies in the memory of the job that called, which is another job's later. Three bugs of this kind were found on 24 December 2026. The kernel now reports any block it frees too late, and the tests fail when it does.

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

<p align="center"><img src="../diagrams/model.svg" alt="Loading a model in 0.33 s, then each token: 24 layers, a vocabulary guess, 2,048 exact rows, sampling, with drafts" width="900"></p>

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

NVIDIA's driver exists only for Linux and Windows, and CUDA does not run on other kernels. IronMind's answer is to run a Linux driver in a small Linux of its own, and put a wall around it.

<p align="center"><img src="../diagrams/gpu.svg" alt="GPU plan: IronMind jobs send whole steps to a GPU queue, a small Linux VM runs nvdriver and CUDA, the GPU is passed through" width="900"></p>

Jobs send whole steps through shared memory, IronMind keeps each job's GPU memory budget and place in the queue, and a crash in the driver takes down only its virtual machine. This is planned, not built.

**The driver: [nvdriver](https://github.com/nvdriver/nvdriver).** It replaces the kernel part of NVIDIA's Linux driver with open code, mostly Rust without the standard library, and runs NVIDIA's own CUDA libraries unchanged. Its project reports CUDA results equal to the stock driver on a GTX 1650 inside a virtual machine, which is the card in the laptop IronMind is developed on. We have not run it yet.

**The Linux around it** holds a kernel, nvdriver, the CUDA libraries and one worker that takes steps from the queue. No desktop, no shell and no network, so it starts fast, stays small and leaves little to attack.

| Step | Work | Done when |
|---|---|---|
| **1 Try** | A Linux PC gives its GPU to a virtual machine that runs nvdriver | A matrix product and a chat give the same answers as with NVIDIA's driver, at 95% of its speed or more |
| **2 Shrink** | Our own tiny Linux image | It is ready for work within 2 s, and uses at most 256 MB before CUDA starts |
| **3 Queue** | Shared memory between IronMind and that Linux, both still under QEMU | Two jobs share the card, and one that goes over its memory limit ends alone |
| **4 Host** | IronMind starts the virtual machine itself: VT-x, a second level of page tables, and the IOMMU | A driver crash leaves IronMind running, and the GPU works again within 5 s |
| **5 Tune** | Large batches, pinned memory, no copies | A model on the GPU is level with a full Linux in repeated runs |

The numbers are goals, not measurements.

**Risks**

- nvdriver is young. Its authors warn that a failed start can hang the machine or leave the GPU unusable until the power is cut, and advise trying it in a virtual machine first.
- The GPU has to be passed through, which WSL2 cannot do. Step 1 needs Linux on the PC itself, and laptops do not always allow it.
- CUDA and the GPU's firmware stay NVIDIA's closed files. IronMind would not ship them; you would install them yourself.
- The Rust part is under the MIT licence, but its link to the Linux kernel declares the GPL. Running it in a separate Linux keeps the two apart.

**Why not put nvdriver straight into IronMind's kernel?** Its Rust core might be portable, but CUDA itself needs Linux underneath, so there would be a driver and no CUDA. A driver bug could also take down the whole system.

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
| `seal/` | X25519, Ed25519, ChaCha20-Poly1305, SHA-512. One unsafe block, the call into the AVX2 code |
| `pack/` | Signed packages, archives, `app.toml`. No hardware access |
| `panel/` | The cards that sandboxed apps build their windows from |
| `host/` | `iron-host`, which builds projects on a PC with compilers |
| `pe/` | Reads and lays out Windows programs. No hardware access |
| `wasm/` | The WebAssembly app runner |
| `bench/` | The AI and security benchmark, the same code for IronMind and Linux |
| `tools/` | Benchmarks and attacks (`iron`), comparisons with Linux, packages (`iron-pack.py`), and the scripts that draw fonts, icons and logo |
| `docker/` | The browser demo |
| `aid/` | Early job runner for Linux and Windows. Unfinished, unused, and does not build |
