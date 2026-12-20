# Windows programs

[← Back to IronMind](../README.md)

IronMind runs 64-bit Windows console programs (`.exe`) with no Windows underneath. This is an early step: today it runs programs that use three Windows functions. Each new function widens what runs.

```
app hello.exe            # from /apps, like a WebAssembly app
app /home/me/tool.exe --mem 32M
```

What the program writes appears in the system messages as `[app <job>] ...`, and `ps`, `kill` and `--mem` work as they do for any job.

## How it runs

| Step | What happens |
|---|---|
| Check | The `pe` crate reads the file and checks every header and table before anything runs. Programs for 32-bit, ARM, windows (GUI) and DLLs are refused with the reason. |
| Lay out | Sections go to their places in memory taken from the job's own budget. Addresses inside the program are fixed for where it landed. |
| Link | Each Windows function the program imports points at a 16-byte piece of code that calls the IronMind kernel. If a function is missing, the program does not start, and the message names every missing function. |
| Run | The program runs in the processor's user mode (ring 3), on its own pages. Only its own code pages can run code. It cannot touch kernel memory, ports or privileged instructions. |
| End | `ExitProcess`, a return from its entry, `kill`, or any fault ends the job. Its pages are closed to user mode before the memory goes back to the pool. |

The system test boots IronMind and runs `hello.exe`. It also runs two broken copies: one reads kernel memory, one tries to stop the processor. Both are stopped with a page fault and a protection fault, and the system goes on.

## Windows functions

| Library | Function | |
|---|---|---|
| kernel32.dll | `GetStdHandle` | standard output and error |
| kernel32.dll | `WriteFile` | to standard output and error |
| kernel32.dll | `ExitProcess` | |

## Not yet

- **Programs built with a full C or C++ runtime** (MSVC, MinGW) need thread-local storage and dozens more functions. These come next, a few at a time.
- **Programs with windows**, such as Word or PowerPoint, need much of Windows itself: its window system, fonts, COM and the Office runtime. The realistic way is to run a real, licensed Windows in a virtual machine under IronMind and show its windows on the desktop. This needs IronMind to become a hypervisor (Intel VT-x and AMD-V), which is a larger project of its own.
- Reading files, the keyboard, threads and the network from a Windows program.
