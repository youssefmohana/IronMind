# Everything in it

[← Back to IronMind](../README.md)

## For AI work

- Several machines work as one team: `tell all run train` trains on all of them at once
- Chat with GGUF models (Qwen2 and Qwen2.5) in a window or the shell, with answers that appear as they are written
- Train neural networks and watch them learn in Neural Lab
- `run bench`: AI and security speed tests, the same code as on Linux
- Every job has a memory budget and a priority, and waits in a queue when memory is short

## For security work

- Memory-safe Rust from the boot code to the apps
- Users, salted and stretched passwords, file rights checked on every operation
- A file system that survives power cuts and detects damaged files with CRC-32
- WebAssembly apps in a sandbox that is attacked in its tests: reads outside memory, endless recursion, a 160 MB table in a 1 MB app, a 64 MB write, foreign imports and bad host pointers all fail cleanly; Windows programs in user mode on their own pages, with thread-local storage, heap, virtual memory and files
- Programs in Rust with IronMind system calls (the `rt` crate), in user mode
- Network on virtual machines: TCP/IP, DHCP, DNS, and downloads with `get http://...`

## For everyday work

- A simple 3D desktop: glossy spheres floating in soft light, each shaded with a highlight and a cool rim. It is drawn once at start, in about 90 ms, so it costs nothing afterwards
- A reactor-style system core with live gauges, glass windows, a dock, a launcher, notifications and window snapping
- Drawn at the screen's own resolution, up to 4K; a status update redraws in about 1.6 ms
- Terminal, Files, Editor, Monitor, Calculator, Clock and Music
- A shell with 130 commands, pipes, scripts and Tab completion

## For Arabic developers

- Arabic letters that join and lines that read right to left
- An Arabic keyboard, switched with Alt+Shift
- The desktop in Arabic, with Egyptian month names and the Hijri date
