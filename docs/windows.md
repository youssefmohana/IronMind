# Windows programs

[← Back to IronMind](../README.md)

IronMind runs 64-bit Windows console programs (`.exe`) with no Windows underneath. It has 93 functions of `kernel32.dll` and a C runtime of 81 functions, enough for console programs in C from MSVC, with the C runtime in DLLs (`/MD`) or inside the program (`/MT`).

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

| Part | What works |
|---|---|
| Output and files | standard output, `CreateFile`, `ReadFile`, `WriteFile`, `SetFilePointer`, `GetFileSize`, `FindFirstFile`, `DeleteFile` |
| Memory | the heap (`HeapAlloc` and the rest), `VirtualAlloc`, `VirtualFree` |
| Threads | thread-local and fiber-local storage, critical sections; one thread per program |
| Text and time | code pages, `MultiByteToWideChar`, the clock and counters |
| C runtime | `printf`, memory and strings, `qsort`, files, `atexit`: a user-mode stand-in for ucrtbase, vcruntime140 and msvcrt |

What a program does to files waits for your yes, see [held changes](shell.md#changes-that-wait-for-your-yes).

## Under attack

`python3 test.py attacks` runs programs that misuse these functions: too many small blocks, texts as long as all of memory, texts without an end, a stack pointer of zero, and 100 programs that call them 4,000 times each with made-up arguments. Each must end alone. On 24 December 2026 four of them, and a program that made files without end, first stopped the whole kernel; [the report](security-and-ai-benchmarks.md) has the causes and the fixes.

## Not yet

- **C++ exceptions**, more than one thread, and programs built with MinGW, which have not been tried.
- **Programs with windows**, such as Word or PowerPoint, need much of Windows itself: its window system, fonts, COM and the Office runtime. The realistic way is to run a real, licensed Windows in a virtual machine under IronMind and show its windows on the desktop. This needs IronMind to become a hypervisor (Intel VT-x and AMD-V), which is a larger project of its own.
- The keyboard and the network from a Windows program.
