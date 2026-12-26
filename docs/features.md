# Everything in it

[← Back to IronMind](../README.md)

## For AI work

- Several machines work as one team: `tell all run train` trains on all of them at once
- Chat with GGUF models (Qwen2 and Qwen2.5) in a window or the shell, with answers that appear as they are written
- Train neural networks and watch them learn in Neural Lab
- Up to 32 agents at once on one copy of a model, each with a share you set. The Agent Deck shows them as cards: a larger card gets more of the model
- `??` explains a failed command, Ctrl+Space finishes a line, `iron fix` repairs a failing test, `git commit` drafts its message: all with the model on your own machine, and all held until you accept
- `run bench`: AI and security speed tests, the same code as on Linux
- Every job has a memory budget, an optional processor budget (`--cpu 50%`) and a priority, and waits in a queue when memory is short
- A chat keeps its speed beside programs that flood the memory: IronMind notices that they slow the model down and holds them back while it writes

## For security work

- What programs do to files is held until you accept it, all in one step or not at all
- Apps ask for each right the first time they need it, and `iron inspect` shows what they did
- Signed packages, with the step back to the version before
- Programs run on page tables of their own, with 24 KB of the kernel in them; code is never writable, data never runs
- A suite of attacks, `./iron bench security`, that must fail before a change goes in: see [the report](security-and-ai-benchmarks.md)
- Memory-safe Rust from the boot code to the apps
- Users, salted and stretched passwords, file rights checked on every operation
- A file system that survives power cuts and detects damaged files with CRC-32
- WebAssembly apps in a sandbox that is attacked in its tests: reads outside memory, endless recursion, a 160 MB table in a 1 MB app, a 64 MB write, foreign imports and bad host pointers all fail cleanly. An app can show windows built from cards; Windows programs in user mode on their own pages, with thread-local storage, heap, virtual memory and files
- Programs in Rust with IronMind system calls (the `rt` crate), in user mode
- Network on virtual machines: TCP/IP, DHCP, DNS, and downloads with `get http://...`

## For everyday work

- A simple 3D desktop: glossy spheres floating in soft light, each shaded with a highlight and a cool rim. It is drawn once at start, in about 90 ms, so it costs nothing afterwards
- A reactor-style system core with live gauges, glass windows, a dock, a launcher, notifications and window snapping
- Drawn at the screen's own resolution, up to 4K; only what changed is drawn again: moving a window takes 2.2 ms and a line in the terminal 0.9 ms at 1080p
- Terminal, Files, Editor, Review, Builds, Agents, Team, Apps, Monitor, Calculator, Clock and Music
- Nine workspaces, windows that float or share the screen, three themes, all reachable by keyboard: `keys` lists them
- An editor with files in tabs, colours for seven languages, find and replace, several places at once and undo
- A shell with 140 commands, local Git, pipes, scripts and Tab completion
- Projects built on a PC you choose and run here in the sandbox

## For Arabic developers

- Arabic letters that join and lines that read right to left
- An Arabic keyboard, switched with Alt+Shift
- The desktop in Arabic, with Egyptian month names and the Hijri date
