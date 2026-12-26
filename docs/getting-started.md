# Getting started

[← Back to IronMind](../README.md)

How to build IronMind, start it in a window or in the browser, and move files onto its disk.

## Run it

From Windows, in this folder (builds inside Ubuntu/WSL, then opens a QEMU window):

    wsl -e bash -l ./run.sh

It starts at 1920 by 1080. `SCREEN=2560x1440 ./run.sh` picks another size.

### In the browser, with Docker

    wsl -e bash -l ./demo.sh [folder with .gguf models]

The first build downloads the Rust and Debian images and took about 20 minutes on a slow connection; later starts take seconds. Models are copied when the IronMind disk is first made, and the disk stays in the Docker volume `rustos-disk`. Without access to Docker, the script asks for your Linux password. Then open <http://localhost:8080/vnc.html?autoconnect=1&resize=scale>. The container holds QEMU, which runs IronMind, and noVNC, which shows its screen. Docker cannot run IronMind by itself, because containers share the Linux kernel. noVNC has no sound, so Music plays silently there.

| Script | Purpose |
|---|---|
| `run.sh` | Build and boot. Add `-display none` for the serial shell only |
| `swarm.sh` | Start several light machines that work as a team, see [Teams](teams.md) |
| `build.sh host` | Build `tools/iron-host`, the program for the PC that [builds your projects](shell.md#projects) |
| `iron bench <suite>` | Attacks, timings and comparisons with Linux, see [the report](security-and-ai-benchmarks.md) |
| `build.sh node` | Build IronMind without the desktop, for machines that only work |
| `demo.sh` | Build and run the Docker demo |
| `test.py` | Boot in QEMU and test the shell, desktop, sound and disk, with restarts and power cuts. Saves `screenshots/`. Set `MODEL` to a .gguf file to test chatting too. `test.py team` tests several machines together |
| `disk.sh` | Copy files between this computer and the IronMind disk |
| `cargo test` | Test everything but the kernel, without booting |
| `cargo run --release -p sh --example host <folder>` | Try the IronMind shell on Linux, with a folder as its disk |
| `tools/assets.py` | Draw the fonts, icons and logo again. Needs Python with Pillow |

The disk is the file `disk.img`, created on the first run and kept after that. Copy files only while IronMind is off:

    wsl -e bash -l ./disk.sh disk.img put notes.txt /notes.txt
    wsl -e bash -l ./disk.sh disk.img ls

## Requirements

Needs Rust with the `x86_64-unknown-uefi` target, `qemu-system-x86` and `ovmf`.

## Keys

| Keys | Action |
|---|---|
| Windows key or Ctrl+Escape | Launcher. Type to search, arrows choose, Enter opens. Enter on anything else runs it in the terminal |
| Alt+Shift | Switch the keyboard between English and Arabic |
| Alt+Tab | Next window |
| Alt+F4 | Close the window |
| Windows key with Enter, E, D, R, B, A, C, T | Terminal, Editor, Files, Review, Builds, Agents, Chat, Team. Caps Lock held down works too, for when your own system keeps the Windows key |
| Windows key with Space | Windows share the screen, or float again |
| Windows key with arrows | Go to the window on that side, or put a floating one there. With Shift, windows change places |
| Windows key with 1 to 9 | Go to a workspace. With Shift, take the window along |
| Windows key with F, M, Q, L | Full size, hide, close, another theme |
| Ctrl+P, Ctrl+Space in Editor | Open any file by a few of its letters; let the model finish the line |
| Ctrl+S, Z, Y, F, H, D, / in Editor | Save, undo, again, find, replace, the same word again, comment |
| Ctrl+R, Ctrl+Z in Files | Rename, undo |
| Space, Left, Right, Up, Down | Music: play or pause, previous, next, louder, quieter |

## The little things

- Cards pop up when a job ends, in green, red or orange, and go away after six seconds.
- The clock on the wallpaper greets you by the time of day, in English or Arabic.
- A pinned model (`model.gguf.sha256` next to it) is checked while it loads, so a swapped file never runs.
- A wrong password waits 2 seconds; passwords go through scrypt with 16 MB of memory for each guess.
- `kill` stops a job at any instruction, and all of its memory comes back at once.
- The shell's `while` loop runs twice as fast as bash's on the same machine.
- A mistake in a shell command restarts only that shell; the system keeps running.
- Pull the power while files are written: the file system comes back with every finished file intact.
