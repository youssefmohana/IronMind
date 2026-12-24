<p align="center"><img src="docs/assets/banner.png" alt="IronMind: an operating system for AI and security work, on its own kernel, written in Rust. By Youssef A. Mehanna"></p>

<h3 align="center">An operating system for AI engineers, from the kernel up, in Rust.</h3>

<p align="center">
<b><a href="#try-it">Try it</a></b> ·
<b><a href="#what-you-can-do-with-it">Features</a></b> ·
<b><a href="#how-it-works">How it works</a></b> ·
<b><a href="#against-linux">Benchmarks</a></b> ·
<b><a href="#where-it-goes-next">Roadmap</a></b> ·
<b><a href="#join-in">Join in</a></b> ·
<b><a href="docs/arabic.md">العربية</a></b>
</p>

<p align="center">
<img src="https://img.shields.io/badge/version-0.6-F47B3C?style=flat-square" alt="Version 0.6">
<img src="https://img.shields.io/badge/kernel-own%2C%20in%20Rust-F47B3C?style=flat-square" alt="Kernel: its own, in Rust">
<img src="https://img.shields.io/badge/system%20checks-62-3CC8B4?style=flat-square" alt="62 system checks">
<img src="https://img.shields.io/badge/license-MIT%20or%20Apache%202.0-8D93A8?style=flat-square" alt="License: MIT or Apache 2.0">
<img src="https://img.shields.io/badge/made%20in-Egypt-CE1126?style=flat-square" alt="Made in Egypt">
</p>

![The IronMind desktop: glossy spheres in soft light over a dark gradient, the clock, the system core with live gauges, a card for a finished job, and the dock](screenshots/desktop.png)

IronMind starts straight into its own kernel. There is no Linux or Windows underneath. The scheduler, memory, drivers, file system, shell, desktop and language-model engine are about 34,000 lines of Rust written for it.

It is built around one idea: **AI work should not need setting up.** Agents share one model by default. Every job has a memory limit. Apps you don't trust run in a sandbox.

> [!IMPORTANT]
> **IronMind is young** and has only been tested in virtual machines. Do not install it on a PC you depend on.

## In numbers

<p align="center"><img src="diagrams/highlights.svg" alt="A chat next to 4 busy programs keeps 95% of its speed, on Linux 49%. 8 agents at once: 101.5 tokens/s, Linux 43.0 as programs of their own. Loading a model: 0.36 s, Linux 0.52 s. A command to 11 machines: 59 ms. A node boots with 96 MB. One chat alone: 36.7 tokens/s, Linux 40.4" width="900"></p>

One laptop, a 0.5B model, the same engine on both sides. Linux still wins when one chat has the whole PC to itself. [Every number, and how it was measured](docs/benchmarks.md).

## Try it

You need Rust and QEMU, or only Docker. On Windows, run these inside WSL.

| You want | Run | You get |
|---|---|---|
| **A window** | `./run.sh` | The full desktop, with sound |
| **Your browser** | `./demo.sh` | The desktop at [localhost:8080](http://localhost:8080/vnc.html?autoconnect=1&resize=scale), from Docker |
| **A team** | `./swarm.sh 4` | Four light machines that share work |

[Getting started](docs/getting-started.md) has every step, and how to [add a language model](docs/models.md).

## What you can do with it

<table>
<tr><td width="50%" valign="top">

### 🧠 Work with AI

- Chat with Qwen2 and Qwen2.5 models, in a window or the shell
- Run 8 agents at once on one copy of a model
- Train small networks and watch them learn
- Give each job a memory limit and a priority

</td><td width="50%" valign="top">

### 🛡️ Stay safe

- Run WebAssembly apps in a sandbox, by default
- Run programs walled off from the kernel
- Refuse a model file that was swapped or damaged
- Lose power without losing finished files

</td></tr>
<tr><td valign="top">

### 🔗 Join machines into a team

- Machines with the same key find each other
- `tell all <command>` runs it on all of them, encrypted
- `ask` goes to a machine that has a model
- A machine without a desktop needs 96 MB

</td><td valign="top">

### 🖥️ Feel at home

- A desktop with 11 apps, up to 4K
- A shell with 130 commands, pipes and scripts
- Simple Windows console programs
- Arabic: joined letters, right to left, its own keyboard

</td></tr>
</table>

[Everything in it](docs/features.md). A team at work:

```
ironmind> tell all run train --mem 8M --wait
iron-4d02: done: loss 0.047, 255/256 correct, 3586 ms
iron-4d03: done: loss 0.047, 255/256 correct, 3592 ms
```

<details>
<summary><b>See more screens</b></summary>

| | |
|---|---|
| ![The shell running neofetch, with a card for a finished training job](screenshots/shell.png) | ![Chat answering a question with a language model](screenshots/9-chat.png) |
| ![Neural Lab after training](screenshots/3-trained.png) | ![The Benchmark app](screenshots/benchmark.png) |
| ![Files and Editor](screenshots/4-editor.png) | ![Music playing](screenshots/7-music.png) |
| ![The desktop with a team of machines](screenshots/14-team.png) | ![The launcher: a search box, every app, and the power buttons](screenshots/launcher.png) |
| ![The terminal in Arabic](screenshots/arabic-terminal.png) | ![The launcher in Arabic](screenshots/arabic-menu.png) |

</details>

## How it works

<p align="center"><img src="diagrams/architecture.svg" alt="IronMind architecture: what you run, crates without hardware access, the kernel, drivers, hardware" width="900"></p>

- **Programs run apart.** Each native program sees only its own memory. If it crashes, only that job ends.
- **Jobs wait their turn.** A job starts when its whole memory limit fits, so a running job never waits for memory.
- **One model, many agents.** One pass over the weights moves up to 8 agents forward.

[Architecture](docs/architecture.md) goes deeper: starting up, tasks, memory, a model answering, and the plan for GPUs.

## Against Linux

| | IronMind | Linux | |
|---|---|---|---|
| Chat next to 4 busy programs | **40.5 tokens/s** | 21.8, or 40.3 with `nice` | 🟠 IronMind |
| 8 agents, one model | **101.5 tokens/s** | 43.0 as 8 programs, 97.0 as one | 🟠 IronMind |
| Load a model from disk | **0.36 s** | 0.52 s | 🟠 IronMind |
| Matrix product, all cores | **419 GFLOPS** | 362 GFLOPS | 🟠 IronMind |
| SHA-256, ChaCha20, memory speed | within 5% | within 5% | ⚪ Even |
| CRC-32 checksums | 113 GB/s | **126 GB/s** | 🔵 Linux |
| One chat, alone | 36.7 tokens/s | **40.4 tokens/s** | 🔵 Linux |

Runs vary by about 10%. Windows is not measured yet. [Benchmarks](docs/benchmarks.md) has the methods, the commands to repeat them, and how IronMind got faster round by round.

## Where it goes next

<p align="center"><img src="diagrams/roadmap.svg" alt="The plan in five steps. 0 Measure: a command for every number. 1 Feel: a key reaches the screen in 4 ms. 2 Agents: 32 at once. 3 Swarm: agents on several PCs. 4 Mixed work: the screen is the scheduler" width="900"></p>

**The big idea: the screen is the scheduler.** Make an agent's card bigger, and the model engine gives it more of the model. It is planned, not built. Two web searches turned up no other system that does this, and it has to pass a benchmark before we claim it works.

- [x] Programs in user mode, cut off from the kernel
- [x] 8 agents on one copy of a model
- [x] All processor cores
- [x] Windows console programs
- [x] Network, and teams of machines
- [ ] Faster than Linux on one chat
- [ ] 32 agents at once
- [ ] App windows for sandboxed apps
- [ ] Real PCs, with an installer
- [ ] GPUs, packages, ARM64, and Rattle

[Roadmap and limits](docs/roadmap.md) has the details and what does not work yet. The reasoning is in the [council report](docs/council-report.md) and the [interface and speed plan](docs/interface-and-speed-plan.md).

## Join in

You don't need to know kernels to help. Most of the code never touches hardware, and it builds and tests on Linux, macOS and Windows.

```sh
git clone https://github.com/youssefmohana/IronMind.git && cd IronMind
cargo test     # everything but the kernel
./run.sh       # the whole system in QEMU, on Linux or WSL
```

| Good first changes | Where |
|---|---|
| `case`, background jobs with `&`, a small `awk` | `sh/` |
| Groups in file rights | `fs/`, `sh/` |
| HTTPS for `get` | `kernel/src/net.rs` |
| Another keyboard layout, more scripts in the fonts | `ui/`, `tools/` |
| A test program built with MinGW | `programs/c/` |
| A page of the docs in your language | `docs/` |

Keep changes small, add a test, and bring numbers with speed claims. [CONTRIBUTING.md](CONTRIBUTING.md) has the rest. Please report security problems privately to the author, not in a public issue.

## All the docs

| Use it | Understand it |
|---|---|
| [Getting started](docs/getting-started.md) | [Architecture](docs/architecture.md) |
| [Language models](docs/models.md) | [Benchmarks](docs/benchmarks.md) |
| [Shell, users and file rights](docs/shell.md) | [Roadmap and limits](docs/roadmap.md) |
| [Teams of machines](docs/teams.md) | [Council report](docs/council-report.md) |
| [Windows programs](docs/windows.md) | [Interface and speed plan](docs/interface-and-speed-plan.md) |
| [العربية](docs/arabic.md) | [Developer desktop plan](docs/developer-desktop-plan.md) |
| [Contributing](CONTRIBUTING.md) | |

## Credits

<table>
<tr>
<td align="center" width="50%"><b>Youssef A. Mehanna</b><br><sub>Author</sub><br><br>Dreamed up IronMind, designed it, and leads its work, from the kernel to the benchmarks.</td>
<td align="center" width="50%"><b>Claude</b> (Anthropic)<br><sub>Contributor</sub><br><br>Helped with the UI and UX: the desktop, the dock, notifications and the look of the shell.</td>
</tr>
</table>

*Why the name:* iron is what rust is made of, and the mind is the AI it runs.

Free and open source, under your choice of the [MIT license](LICENSE-MIT) or the [Apache License 2.0](LICENSE-APACHE). Anything you contribute is licensed the same way.

<p align="center"><sub>Made in Egypt, for developers everywhere, in English and العربية.<br>If IronMind made you smile, give it a ⭐ so more people find it.</sub></p>
