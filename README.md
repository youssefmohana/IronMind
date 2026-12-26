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
<img src="https://img.shields.io/badge/system%20checks-100-3CC8B4?style=flat-square" alt="100 system checks">
<img src="https://img.shields.io/badge/license-MIT%20or%20Apache%202.0-8D93A8?style=flat-square" alt="License: MIT or Apache 2.0">
<img src="https://img.shields.io/badge/made%20in-Egypt-CE1126?style=flat-square" alt="Made in Egypt">
</p>

<p align="center"><img src="docs/assets/demo.gif" alt="A recording of IronMind: neofetch in the terminal, a question answered in Chat, eight agents at work as cards in the Agent Deck, and a network that learns in Neural Lab" width="900"></p>

<p align="center"><sub>Recorded inside IronMind, running in a virtual machine on a laptop. The answers come from a model on the same laptop, with no cloud.</sub></p>

IronMind starts straight into its own kernel. There is no Linux or Windows underneath. The scheduler, memory, drivers, file system, shell, desktop and language-model engine are about 49,000 lines of Rust written for it, and the whole system is one file of 5.4 MB.

It is built around one idea: **let AI agents work on your PC, without handing them your PC.**

| 🧠 They share | 🛡️ They are held | 🖥️ You decide |
|---|---|---|
| Up to 32 agents on **one** copy of a model | Every program runs cut off from the kernel, with a memory limit | What programs do to your files waits for **your yes** |

> [!IMPORTANT]
> **IronMind is young.** It has only been tested in virtual machines, and nobody outside the project has reviewed its security. Do not install it on a PC you depend on.

## In numbers

<p align="center"><img src="diagrams/highlights.svg" alt="A chat next to 4 busy programs keeps 98% of its speed, on Linux 51%. 8 agents at once: 122 tokens/s, Linux 42 as programs of their own. A program cut off from the rest starts in 2.1 ms, with bubblewrap on Linux in 6.2 ms. A command to 11 machines: 32 ms. A node boots with 96 MB. One chat alone: 38.8 tokens/s, Linux 41.1" width="900"></p>

One laptop, a 0.5B model, the same engine on both sides. Linux still wins when one chat has the whole PC to itself, and on raw matrix math. [Every number, and how it was measured](docs/benchmarks.md).

## Try it

You need Rust and QEMU, or only Docker. On Windows, run these inside WSL.

| You want | Run | You get |
|---|---|---|
| **A window** | `./run.sh` | The full desktop, with sound |
| **Your browser** | `./demo.sh` | The desktop at [localhost:8080](http://localhost:8080/vnc.html?autoconnect=1&resize=scale), from Docker |
| **A team** | `./swarm.sh 4` | Four light machines that share work |

[Getting started](docs/getting-started.md) has every step, and how to [add a language model](docs/models.md).

## What you can do with it

### 🧠 Run a team of agents

<table><tr><td width="56%"><img src="screenshots/agents.png" alt="The Agent Deck: eight agents as cards, one larger than the others"></td><td valign="top">

**The screen is the scheduler.** Each agent is a card. Make a card bigger, and its agent gets more of the model.

- Up to 32 agents at once on one copy of a model
- Chat with Qwen2 and Qwen2.5 models, in a window or the shell
- `??` explains why a command failed
- `iron fix` repairs a failing test, and you approve the change

</td></tr></table>

### 🛡️ Say yes before anything changes

<table><tr><td valign="top">

**Programs write to a copy.** Review shows every change. Accept it, or throw it away, all in one step.

- Signed apps ask before they touch a folder, the network or the model
- A damaged or swapped model file is refused
- `./iron bench security` attacks the system in more than 35 ways: [see the results](#under-attack)
- Finished files survive a power cut

</td><td width="56%"><img src="screenshots/review.png" alt="Review: what a program changed, waiting for a yes"></td></tr></table>

### 🔗 Turn spare machines into a team

<table><tr><td width="56%"><img src="screenshots/14-team.png" alt="The desktop with a team of machines and how busy each one is"></td><td valign="top">

**No server, no setup.** Machines with the same key find each other, and talk encrypted.

```
ironmind> tell all run train --mem 8M --wait
iron-4d02: done: loss 0.047, 255/256 correct
iron-4d03: done: loss 0.047, 255/256 correct
```

- `ask` goes to a machine that has a model
- A machine without a desktop needs 96 MB of memory

</td></tr></table>

### 🖥️ And work in it

- **16 apps** in nine workspaces, up to 4K: an editor with tabs, Files, Review, Builds, Monitor, Music and more
- **140 commands** in the shell, with Git, pipes, scripts and Tab completion
- **Projects** built on a PC you choose, and run here in the sandbox
- **Simple Windows console programs**, without Windows
- **Arabic**: joined letters, right to left, its own keyboard

[Everything in it](docs/features.md).

<details>
<summary><b>See more screens</b></summary>

| | |
|---|---|
| ![Chat answering a question with a language model](screenshots/9-chat.png) | ![An app asks before it may read a folder](screenshots/question.png) |
| ![Neural Lab after training](screenshots/3-trained.png) | ![Files and Editor](screenshots/4-editor.png) |
| ![Music playing](screenshots/7-music.png) | ![The launcher: a search box and every app](screenshots/2-menu.png) |
| ![The terminal in Arabic](screenshots/arabic-terminal.png) | ![The launcher in Arabic](screenshots/arabic-menu.png) |

</details>

## How it works

<p align="center"><img src="diagrams/architecture.svg" alt="IronMind architecture: what you run, crates without hardware access, the kernel, drivers, hardware" width="900"></p>

- **Programs run apart.** Each native program sees only its own memory. If it crashes, only that job ends.
- **Jobs wait their turn.** A job starts when its whole memory limit fits, so a running job never waits for memory.
- **One model, many agents.** One pass over the weights moves up to 8 agents forward, and up to 32 take turns.

[Architecture](docs/architecture.md) goes deeper: starting up, tasks, memory, a model answering, and the plan for GPUs.

## Against Linux

| | IronMind | Linux | |
|---|---|---|---|
| 8 agents, a program each on Linux | **122 tokens/s** | 42 | 🟠 IronMind |
| Chat next to 4 busy programs | **41.3 tokens/s** | 23.0 as it comes | 🟠 IronMind |
| Start a program that is cut off | **2.1 ms** | 6.2 with bubblewrap, 565 with Docker | 🟠 IronMind |
| Load a model from disk | **0.33 s** | 0.97 s | 🟠 IronMind |
| The same chat, Linux tuned with `nice` | 41.3 tokens/s | 41.5 | ⚪ Even |
| 8 agents, one batched program on Linux | 122 tokens/s | 118 | ⚪ Even |
| SHA-256, ChaCha20, memory speed | within 6% | slightly ahead | ⚪ Even |
| 32 agents, one batched program on Linux | 135 tokens/s | **142** | 🔵 Linux |
| One chat, alone | 38.8 tokens/s | **41.1** | 🔵 Linux |
| Matrix product, all cores | 359 GFLOPS | **396** | 🔵 Linux |
| CRC-32 checksums | 113 GB/s | **140** | 🔵 Linux |
| Start a plain program, not cut off | — | **0.7 ms** | 🔵 Linux |

The same Rust code runs on both, on one laptop, and runs vary by 10 to 20%. Windows is not measured yet. [Benchmarks](docs/benchmarks.md) has the methods, the commands to repeat them, and how IronMind got faster round by round.

## Under attack

`./iron bench security` runs hostile programs against IronMind itself. **30 kinds of attack, 30 runs each: all 900 contained.** Only the attacking job ended, and the system kept running.

| A program tries to | Contained | Prompt is back after |
|---|---|---|
| Touch the kernel's memory, or change its own code | **180 of 180** | 1.6 to 2.2 ms |
| Use privileged instructions, or raise its rights | **300 of 300** | 1.6 to 1.9 ms |
| Trick the kernel into using a forbidden address | **150 of 150** | 1.5 to 4.0 ms |
| Overflow its stack | **60 of 60** | 1.6 to 2.1 ms |
| Go over its memory limit | **30 of 30** | 4.2 ms |
| Use up the kernel's own memory | **90 of 90** | 2.7 to 64.6 ms |
| Read what an earlier program left behind | **30 of 30** | 6.6 ms |
| Break the WebAssembly sandbox with a memory bomb or endless recursion | **60 of 60** | 1.5 to 1.6 ms |

**A chat keeps going during an attack.** It writes 41.9 tokens/s alone, 40.7 beside 4 endless programs, and 32.8 beside 4 that flood the memory.

<details>
<summary><b>More results: fuzzing, cryptography against OpenSSL, and a 30-minute attack</b></summary>
<br>

| Test | Result |
|---|---|
| Windows calls with made-up arguments, 4,000 for each program | 300 of 300 programs ended alone |
| Damaged input to every parser, 10 minutes each | No crash |
| Random attacks for 30 minutes, 16,540 programs | No halt, 73 KB of kernel memory not returned |
| Damaged model files, 8 kinds | 8 of 8 refused |
| Forged and repeated team traffic | No false member got in |
| Does the time of the cryptography give secrets away? | No sign of it: \|t\| is 2.5 at most, and 4.5 counts as a leak |
| `unsafe` blocks without a written reason | 0 of 240 |

OpenSSL is still faster, on one core:

| | IronMind | OpenSSL |
|---|---|---|
| ChaCha20-Poly1305 | 1,021 MB/s | **2,465 MB/s** |
| Ed25519 signatures checked | 5,678 a second | **9,988 a second** |
| X25519 key agreements | 20,933 a second | **34,108 a second** |

</details>

**What this does not show.** These are the project's own attacks, run in virtual machines on one laptop. Linux contains attacks like these too, and has decades of outside review behind it. The cryptography is unaudited, no Spectre or Meltdown exploit was tried, and there is no signed boot or disk encryption yet. The [full report](docs/security-and-ai-benchmarks.md) lists every attack, what worked before it was fixed, and what remains.

## Where it goes next

<p align="center"><img src="diagrams/roadmap.svg" alt="The plan in five steps. Built: 0 Measure, a command for every number. 1 Feel, keys show within a frame. 2 Agents, 32 at once. 4 Mixed work, the screen is the scheduler. Next: 3 Swarm, agents on several PCs" width="900"></p>

**The big idea: the screen is the scheduler.** Make an agent's card bigger, and the model engine gives it more of the model. This works now: in the system test, a card with four shares gets more words than any other. Two web searches turned up no other system that does this.

- [x] Programs in user mode, cut off from the kernel
- [x] 32 agents on one copy of a model, with shares
- [x] All processor cores
- [x] Windows console programs
- [x] Network, and teams of machines
- [x] Changes that wait for your yes, Git, and projects built on another PC
- [x] Signed packages, and windows for sandboxed apps
- [ ] Faster than Linux on one chat
- [ ] Real PCs, with an installer
- [ ] A second look at the security by someone else
- [ ] ARM64, and Rattle

**Next big step: GPUs, with [nvdriver](https://github.com/nvdriver/nvdriver).** It is an open NVIDIA driver for Linux, written in Rust, that runs the normal CUDA libraries. The plan is to run it in a tiny Linux of our own, made only for GPU work, while IronMind stays in charge:

- [ ] Run CUDA through nvdriver in a small virtual machine, on one GTX 1650
- [ ] Our own tiny Linux: a kernel, nvdriver, CUDA and one worker, nothing else
- [ ] A GPU queue, so agents and training jobs share the card, each with a memory limit
- [ ] IronMind starts that Linux itself, and restarts it if the driver crashes
- [ ] Tune it until a model runs as fast as on a full Linux with NVIDIA's own driver

None of this is built yet. [The GPU plan](docs/architecture.md#gpus-the-plan) has the goals and the risks.

[Roadmap and limits](docs/roadmap.md) has the details and what does not work yet. The reasoning is in the [council report](docs/council-report.md), the [interface and speed plan](docs/interface-and-speed-plan.md), the [developer desktop plan](docs/developer-desktop-plan.md) and the [security and AI benchmarks](docs/security-and-ai-benchmarks.md).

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
| [Contributing](CONTRIBUTING.md) | [Security and AI benchmarks](docs/security-and-ai-benchmarks.md) |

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
