# Getting started

[← Back to IronMind](../README.md)

How to build IronMind, start it in a window or in the browser, and move files onto its disk.

## Run it

From Windows, in this folder (builds inside Ubuntu/WSL, then opens a QEMU window):

    wsl -e bash -l ./run.sh

### In the browser, with Docker

    wsl -e bash -l ./demo.sh [folder with .gguf models]

The first build downloads the Rust and Debian images and took about 20 minutes on a slow connection; later starts take seconds. Models are copied when the IronMind disk is first made, and the disk stays in the Docker volume `rustos-disk`. Without access to Docker, the script asks for your Linux password. Then open <http://localhost:8080/vnc.html?autoconnect=1&resize=scale>. The container holds QEMU, which runs IronMind, and noVNC, which shows its screen. Docker cannot run IronMind by itself, because containers share the Linux kernel. noVNC has no sound, so Music plays silently there.

| Script | Purpose |
|---|---|
| `run.sh` | Build and boot. Add `-display none` for the serial shell only |
| `swarm.sh` | Start several light machines that work as a team, see [Teams](teams.md) |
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
| Ctrl+S | Save in Editor |
| Space, Left, Right, Up, Down | Music: play or pause, previous, next, louder, quieter |
