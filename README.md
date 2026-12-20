<p align="center"><img src="logo.svg" width="128" alt="The IronMind logo: a hexagonal ironmind core with a cyan signal through it"></p>

# IronMind

An operating system for AI work, written in Rust. It boots from UEFI and runs on its own kernel, with no Linux underneath.

By **Youssef A. Mehanna**.

*Why the name:* iron is what rust is made of, and the mind is the AI it runs. IronMind is the next-generation OS for AI engineering and security work: memory-safe from the kernel up, with every app and AI job held inside its own budget. The logo is an iron core with a signal running through it. (The project folder and crates are still called `rustos`.)

![The IronMind desktop](screenshots/desktop.png)

![The launcher and the shell](screenshots/shell.png)

## Run it

From Windows, in this folder (builds inside Ubuntu/WSL, then opens a QEMU window):

    wsl -e bash -l ./run.sh

### In the browser, with Docker

    wsl -e bash -l ./demo.sh [folder with .gguf models]

The first build downloads the Rust and Debian images and took about 20 minutes on a slow connection; later starts take seconds. Models are copied when the IronMind disk is first made, and the disk stays in the Docker volume `rustos-disk`. Without access to Docker, the script asks for your Linux password. Then open <http://localhost:8080/vnc.html?autoconnect=1&resize=scale>. The container holds QEMU, which runs IronMind, and noVNC, which shows its screen. Docker cannot run IronMind by itself, because containers share the Linux kernel. noVNC has no sound, so Music plays silently there.

| Script | Purpose |
|---|---|
| `run.sh` | Build and boot. Add `-display none` for the serial shell only |
| `demo.sh` | Build and run the Docker demo |
| `test.py` | Boot in QEMU and test the shell, desktop, sound and disk, with restarts and power cuts. Saves `screenshots/`. Set `MODEL` to a .gguf file to test chatting too |
| `disk.sh` | Copy files between this computer and the IronMind disk |
| `cargo test` | Test everything but the kernel, without booting |
| `cargo run --release -p sh --example host <folder>` | Try the IronMind shell on Linux, with a folder as its disk |
| `tools/assets.py` | Draw the fonts, icons and logo again. Needs Python with Pillow |

The disk is the file `disk.img`, created on the first run and kept after that. Copy files only while IronMind is off:

    wsl -e bash -l ./disk.sh disk.img put notes.txt /notes.txt
    wsl -e bash -l ./disk.sh disk.img ls

## Benchmarks: IronMind against Linux

![The Benchmark app](screenshots/benchmark.png)

One laptop, an Intel i7-9750H with 6 cores and 12 threads. Both sides run the same Rust code, so the numbers compare the operating systems rather than the programs. IronMind runs with KVM inside Docker inside WSL2, which is two layers of virtualization. Linux is Ubuntu in WSL2, with one. Runs vary by about 10%, more when Windows is busy.

### AI and security, `run bench`

Six tests, all cores, best of three runs each:

| Area | Test | IronMind | Linux | IronMind ÷ Linux |
|---|---|---|---|---|
| AI | f32 matrix product | **25.43** GFLOPS | 24.71 GFLOPS | 1.03 |
| AI | LLM int8 weights streamed | **14.66** GB/s | 14.93 GB/s | 0.98 |
| AI | memory read | **16.37** GB/s | 16.81 GB/s | 0.97 |
| Security | SHA-256 hashing | **531.13** MB/s | 548.79 MB/s | 0.97 |
| Security | ChaCha20 encryption | **1391.8** MB/s | 1354.1 MB/s | 1.03 |
| Security | CRC-32 integrity | **9.24** GB/s | 9.35 GB/s | 0.99 |

```text
f32 matrix product         IronMind ████████████████████████████▏  25.43 GFLOPS
                           Linux  ███████████████████████████▏   24.71 GFLOPS
LLM int8 weights streamed  IronMind ███████████████████████████▏   14.66 GB/s
                           Linux  ████████████████████████████▏  14.93 GB/s
memory read                IronMind ███████████████████████████▏   16.37 GB/s
                           Linux  ████████████████████████████▏  16.81 GB/s
SHA-256 hashing            IronMind ███████████████████████████▏   531.13 MB/s
                           Linux  ████████████████████████████▏  548.79 MB/s
ChaCha20 encryption        IronMind ████████████████████████████▏  1391.8 MB/s
                           Linux  ███████████████████████████▏   1354.1 MB/s
CRC-32 integrity           IronMind ████████████████████████████▏  9.24 GB/s
                           Linux  ████████████████████████████▏  9.35 GB/s
```

IronMind matches Linux on every test, within the noise. Here's why that's worth something:

- IronMind has no hardware floating point outside its assembly, because the kernel is compiled for software floats. Every hot loop here is AVX2 assembly or integer code, so nothing falls back to slow software floats.
- Helper cores spin a few milliseconds between pieces of work and only then sleep. Under virtualization a wake-up costs a lot, so this keeps them cheap.
- Small array shifts and copies become calls to `memmove` without SSE. SHA-256 was 9 times slower than on Linux until its rounds were rewritten with named variables (round 4 below).

Run the same tests on any Linux, macOS or Windows machine with Rust:

    cargo run --release -p bench --example suite        # THREADS=n to choose the cores

In IronMind, type `run bench --mem 256M`, or open the Benchmark app in the dock and press **Run benchmark**. Without `--mem` a job gets 16 MB, small enough to fit in the processor's cache, so the two memory tests then say `cache read` instead of measuring memory.

### A language model: Qwen2.5-Coder 0.5B

Three questions per run, four runs each, medians. Both use the same settings, so drafting and sampling behave the same. IronMind runs with KVM in Docker in WSL2, with the desktop on; Linux runs in WSL2 with the model file already in its cache:

| | Loading | First word | Answers | Round 5 |
|---|---|---|---|---|
| Linux, 8 threads | **0.5 s** | **0.21 s** | **30.2** tokens/s | 0.9 s, 28.0 |
| IronMind, 8 cores, with the desktop | **0.5 s** | 0.22 s | 29.2 tokens/s | 2.0 s, 23.0 |

In the three runs the laptop left alone, IronMind loaded in 0.4 to 0.5 s and answered at 28 to 32 tokens/s, Linux at 0.4 to 0.6 s and 29 to 34. Within this laptop's noise, the two now tie.

What changed during this work, on IronMind:

```text
Loading     start  ██████████████████████████████▏  6.2 s
            round 5 █████████▋                      2.0 s
            now    ██▍                              0.4 to 0.5 s
First word  start  ██████████████████████████████▏  about 0.8 s
            now    ████████▎                        0.22 s
Answers     start  ███████████████████▍             18.5 tokens/s
            now    ██████████████████████████████▏  29.2 tokens/s
```

**Round 6: loading four times faster.** Measured inside IronMind, loading spent its time on one core while the others waited. Each fix keeps every weight the same, and the answers to the test questions stayed byte for byte the same:

- **Checksum:** every file read is checked with CRC-32. It now folds 64 bytes a step with carry-less multiplication (PCLMULQDQ, the method zlib and Linux use) instead of tables: 0.20 s became 0.03 s.
- **Order of factors:** a second pass put each matrix's factors in the order the assembly reads them, on one core. Conversion now writes them in that order directly, on every core: 0.23 s saved.
- **Clearing memory:** about 400 MB of new matrices were filled with zeros, then overwritten. They are now left as they are until converted, which fills every value: 0.17 s saved. The two 1 MB read buffers are kept from one matrix to the next.
- **Q6_K:** one integer division per weight became a multiplication by a rounded-up inverse, exact for every value Q6_K can hold (checked for every divisor). The vocabulary split now runs without bounds checks. On one core, the two formats went from 1.1 s to 0.67 s.

Linux gains from the last three as well, since it runs the same engine.

**Answers:** IronMind keeps the model in 1 GB pages, and the host backs its memory with 2 MB pages, so the nested virtual machine costs little. Both systems read about 375 MB of weights per token from memory, close to what this laptop's memory delivers, so neither can go much faster without reading fewer bytes.

**Bytes per token, the limit on both systems.** Every token reads the weights from memory, at 15 to 17 GB/s on this laptop. Round 5 cuts what it reads from 556 MB to about 375 MB, without changing a single weight:

| Weights | In the file | Round 4 | Round 5 |
|---|---|---|---|
| q, k, output, gate, up, half of v | Q5_0, 5.5 bits | 9 bits | 6 bits, packed as in the file |
| down, half the layers | Q4_K, 4.5 bits | 9 bits, rounded | 6 bits, now exact |
| down, other half | Q6_K, 6.6 bits | 9 bits, rounded | 9 bits, rounded |
| vocabulary, 151,936 × 896 | Q8_0, 8.5 bits | 9 bits, 153 MB | 5 bits for a guess, 85 MB, then 256 rows exact |

- **Packed weights.** A block of 32 weights is `factor × q − offset`, with q in 4 bits, plus a fifth bit for Q5_0. A row times a vector is `Σ x_scale · (factor · Σ q·x − offset · Σ x)`, and the sums Σx are worked out once per vector, not once per row. The assembly unpacks the 4-bit values with two AND instructions and multiplies them with `vpmaddubsw`, 64 values at a time.
- **The vocabulary in halves.** Each 8-bit weight is exactly `16 h + l`, with h and l of 4 bits each, kept in two separate planes. The high halves alone estimate every token's score: `factor · (16 Σ h·x + 7.5 Σ x)`. That reads half the bytes, and its error is at most 7.5 × factor × Σ|x| per block. The 256 best guesses then get their exact score from both halves, and every other token scores −∞. Answers use the 20 most likely tokens. Over 20 coding questions, the guess always ranked the 40 most likely among its top 80, so 256 leaves a wide margin. The answers to all 20 came out byte for byte the same as with every row exact, about 16 KB of text. This is measured, not proven: if answers ever differ, the margin can be raised.

Earlier rounds, all still in place:

1. **Disk:** NVMe reads go straight into the model's memory, 8 commands of 512 KB per doorbell, while the other cores convert the previous megabyte. The checksum runs on every core and is combined with GF(2) arithmetic.
2. **Math:** softmax, attention and the search for the most likely tokens moved from software floats into AVX2 assembly.
3. **Cores:** helpers spin between tokens instead of sleeping. QEMU allocates the guest's memory before boot, as a real machine has it.
4. **Batches:** the question is read 8 tokens per pass over the weights, each 48 KB piece of a matrix staying in the cache for all 8, so the first word comes 4 times sooner. Drafting guesses up to 4 tokens from earlier in the conversation and checks them in the same pass, keeping answers bit for bit the same; the engine measures what an extra token costs and drafts only when it pays.

## Chat with a language model

Copy a Qwen2 or Qwen2.5 chat model in GGUF format to the disk while IronMind is off, then open Chat and click Load:

    wsl -e bash -l ./disk.sh disk.img put model.gguf /models/model.gguf

In the terminal: `chat` loads the first model, `ask <question>` asks it.

Speed depends on KVM, the processor's hardware virtualization. Measured on one laptop with a 0.5B model and 8 cores:

| | With KVM | Emulated |
|---|---|---|
| Loading the model | 4.8 s | 36 to 70 s |
| Answers | 22.6 tokens/s | 0.5 to 1.7 tokens/s |
| `run bench 512` | 60.8 GFLOPS | 0.9 GFLOPS |

The Docker demo uses KVM whenever the computer has it. For `run.sh` and `test.py`, Ubuntu lets you use it once your account is in the `kvm` group:

    wsl -e sudo usermod -aG kvm $(wsl -e whoami)
    wsl --shutdown

The second command stops everything that runs in WSL. `run.sh` uses KVM by itself when it can. The engine also runs on Linux, without IronMind:

    cargo run --release -p llm --example chat -- model.gguf ask "What is the capital of France?"

`THREADS=n` sets how many cores it uses. How the two compare is in [Benchmarks](#benchmarks-rustos-against-linux).

**Pinning a model.** A file next to the model with its SHA-256, such as `/models/model.gguf.sha256`, makes `chat` refuse the model unless it matches. IronMind checks it while loading, so a swapped or damaged model never runs. Make it where the model was downloaded, then copy it with the model:

    sha256sum model.gguf > model.gguf.sha256
    wsl -e bash -l ./disk.sh disk.img put model.gguf.sha256 /models/model.gguf.sha256

## The shell

The Terminal window and the serial port run the same shell, written in Rust for IronMind. It has 116 commands and the shell language most scripts use:

- **Files:** `ls` (with `-l`, `-a`, `-R`, `-h`, `-t`, `-S`), `cd`, `pwd`, `cat`, `cp`, `mv`, `rm -r`, `mkdir -p`, `touch`, `tree`, `find`, `du`, `df`, `stat`, `less`.
- **Text:** `grep` (with regular expressions and `-i -v -n -c -r -o -w -E -A -B -C`), `sed`, `sort` (with keys), `uniq`, `cut`, `tr`, `head`, `tail`, `wc`, `diff`, `paste`, `column`, `xargs`, `base64`, `sha256sum`, `hexdump`, `bc`, and more.
- **System:** `ps`, `top`, `kill`, `free`, `uptime`, `date`, `cal`, `uname`, `neofetch`, `lscpu`, `lspci`, `dmesg`, `reboot`, `shutdown`.
- **Language:** pipes, `>`, `>>`, `<`, `2>&1`, `&&`, `||`, `;`, variables, `$(...)`, `$((...))`, quotes, `*` and `?` and `[...]` in file names, `if`, `for`, `while`, `until`, functions, `alias`, `source`, and `!!` for the last command.
- **Typing:** colors, Tab completion of commands and paths, suggestions from history (Right arrow takes them), Up and Down for history, Ctrl+C stops a command, Ctrl+L clears, Ctrl+A, E, U, K and W edit the line, Page Up and the mouse wheel scroll.
- **Users:** `su`, `passwd`, `useradd`, `userdel`, `users`, `whoami`, `id`, `chmod`, `chown`.
- **IronMind:** `run`, `chat`, `ask`, `app`, `edit <file>` (opens Editor), `open <app>`.

`help` lists every command, `help <command>` explains one. Each shell has its own memory: a mistake in a command restarts only that shell, and the system keeps running.

Compared with bash and GNU coreutils on the same Linux computer, with the same inputs, every tested case gives the same output. Most commands are as fast or faster, and a 20000-round `while` loop takes 63 ms against 126 ms in bash. Some are still slower: sorting by several keys (400 ms against 181 ms), `base64` (77 ms against 40 ms) and `sha256sum` (50 ms against 28 ms).

## Users and file rights

Every file and folder has an owner. The owner can always read and change it, root can do anything, and everyone else gets the rights set with `chmod`: `644` or `o+r` lets them read, `666` or `a+w` lets them change it too, and `600` closes it. To reach a file you need to be able to read every folder above it, so a private folder hides everything inside it. The kernel checks these rights on every file operation, whether it comes from a shell, an app, an AI job or the Files window. A job has the rights of the user who started it.

| Folder | Owner | Others |
|---|---|---|
| `/etc` (with `/etc/users`, readable by root only) | root | read |
| `/home/<user>` | the user | nothing |
| `/tmp`, `/models` | root | read and add; only the owner of a file can delete it |
| `/apps`, everything else root makes | root | read |

```
useradd youssef        # root only: a user with a private /home/youssef
passwd youssef         # typed twice, never shown
su youssef             # root needs no password; anyone else does
chmod 600 notes.txt    # only I can read it
exit                   # back to who you were before su
```

Passwords are stored salted and stretched (20,000 rounds of SHA-256, about 20 ms per check), and a wrong one waits 2 seconds before saying so. While root has no password, shells start as root, as on a new machine. After `passwd` for root they start as `guest`, who can read shared files and write only in `/tmp`.

`find`, `tree`, `du` and `ls -R` ask the kernel for a whole folder tree in one call. The file table is kept in memory sorted by path, so a folder and everything in it is one range of it, and nothing is read from disk. On 20,400 files, one pass looking for a name takes 0.63 ms, 2.8 times faster than listing folder by folder, even before counting the trip between the shell and the kernel that each folder would cost. Folders you may not read are skipped.

Disks made by earlier versions keep working: their files become root's, readable by everyone, and the file table is rewritten in the new format on the first change.

## العربية: for Arabic developers

IronMind speaks Arabic, made with developers in Egypt and the Arab world in mind.

<p align="center"><img src="screenshots/arabic-terminal.png" width="49%"> <img src="screenshots/arabic-clock.png" width="49%"></p>

- **Letters join** the way Arabic is written: each letter takes its first, middle, last or alone shape, and lam with alef becomes one letter (لا). Vowel marks sit on their letter.
- **Right to left:** Arabic lines read from the right. English words, file names and numbers inside them keep their own order, and brackets turn to face the right way, so `echo "مرحبا يا مطوري مصر! IronMind 0.6"` shows the way you would write it. Code and commands in an English line stay left to right.
- **Arabic keyboard:** Alt+Shift, or the `EN` / `ع` button in the top bar, switches to the Arabic 101 layout, as on Windows. The lam-alef key types لا, Shift gives vowel marks and hamza forms.
- **Arabic interface:** the `العربية` button in the launcher turns app names, menus, buttons and dates into Arabic. Search finds apps by either name. `English` turns it back.
- **Dates:** in Arabic, the top bar and Clock show the day and month as used in Egypt (يناير, فبراير...) with Eastern Arabic digits (١٢٣). The Clock also shows the Hijri date, in both languages.
- **Arabic everywhere:** file and folder names, file contents, the shell and its pipes all take Arabic text. It is stored as UTF-8, so files are the same on any other system.

The Hijri date uses the arithmetic calendar, so it can be one day off the month start announced in Egypt. Window layouts stay left to right in Arabic; only text turns around.

## Requirements

Needs Rust with the `x86_64-unknown-uefi` target, `qemu-system-x86` and `ovmf`.

## What works

- **Desktop:** a deep-space look with glass windows, a top bar with the time and the load, a dock with every app, and a live "system core" ring showing processor, AI memory and disk. A launcher finds apps as you type, or runs what you type in the terminal. Windows move, resize, minimize, and snap to the screen edges.
- **Apps:** Terminal, Chat, Files, Editor, Monitor (processor, memory, jobs), Neural Lab (live view of a training run), Benchmark (AI and security speed, the same tests as on Linux), Music, Calculator, Clock with stopwatch, System.
- **Sound:** an AC97 driver. Music computes its songs itself, there are no sound files.
- **Processor cores:** one core runs the system and all tasks. The others help with the math of AI jobs.
- **AI jobs:** each has a memory budget and a priority. A job that exceeds its budget is stopped on its own and all its memory comes back. Jobs that do not fit wait in a queue.
- **Storage:** an NVMe disk driver that reads straight into memory, up to 8 large commands at a time, and a file system that survives power cuts and detects damaged files. Training saves the network to `/models/circle.rnn`, and `run infer` loads it. IronMind never formats a disk unless told to with `format --erase`.
- **Language models:** loads GGUF files and chats with them, with the answer appearing as it is written. Tested with Qwen2.5-Coder 0.5B: the same tokens as Ollama, the same most likely next word, and close scores. IronMind works out the memory a model needs and gives its job exactly that budget.
- **Tensors:** matrix math in AVX2 or SSE assembly, and neural network training.

### Keys

| Keys | Action |
|---|---|
| Windows key or Ctrl+Escape | Launcher. Type to search, arrows choose, Enter opens. Enter on anything else runs it in the terminal |
| Alt+Shift | Switch the keyboard between English and Arabic |
| Alt+Tab | Next window |
| Alt+F4 | Close the window |
| Ctrl+S | Save in Editor |
| Space, Left, Right, Up, Down | Music: play or pause, previous, next, louder, quieter |

## Code

| Folder | Contents |
|---|---|
| `ai/` | Job admission policy, tensors, training. No hardware access |
| `bench/` | The AI and security benchmark, the same code for IronMind and Linux |
| `fs/` | File system. The design is described at the top of `src/lib.rs` |
| `llm/` | Language models: GGUF files, tokenizer, transformer. No hardware access |
| `sh/` | The shell and its commands. No hardware access, so it also runs on Linux |
| `ui/` | Drawing, windows, apps. No hardware access |
| `kernel/` | Boot, memory, interrupts, tasks, processor cores, drivers, shell |
| `docker/` | The browser demo |
| `aid/` | Early job runner for Linux/Windows. Unfinished and unused |

## Limits

- No network or USB. Sound only on AC97 cards, which virtual machines have and current PCs do not.
- One NVMe disk, used whole, without partitions. Windows and Linux cannot read it directly. Use `disk.sh`.
- Every file change rewrites the whole file and the file table, which is slow for very large files.
- No GPU. CUDA does not run on custom kernels.
- All tasks share one processor core. Only matrix math uses the others.
- Only built-in jobs and commands. There is no way to load programs yet, so Linux programs do not run.
- The shell has no background jobs (`&`), no `case` and no `awk`. `cp` handles files up to 32 MB.
- Rights are owner and everyone else; there are no groups yet. The desktop has no sign-in screen: the Files window and Terminal use the rights of the user the terminal's shell runs as.
- Chat models: Qwen2 and Qwen2.5 only, in the formats Q4_0, Q4_K, Q5_0, Q6_K and Q8_0. One at a time, up to 2048 tokens per conversation. Weights take 9 bits each in memory, whatever the file uses.
- Language models need a processor with AVX2. Without it they run, but far too slowly to be useful.
- Keyboards: US and Arabic layouts. The fonts cover Latin, Greek, Cyrillic and Arabic letters; other scripts such as Chinese show as question marks. Arabic shows in the desktop, not in the serial console.
- Jobs share the kernel's address space. Budgets limit what they allocate, but a faulty job can still write over kernel memory.
- Tested only in QEMU. `test.py` has only run with software emulation; with KVM, the Docker demo was tried by hand. Do not install it on a real PC.

## Next steps

The goal is a system that can stand on its own, as Arch Linux does. The order matters, because each step needs the one before:

1. Programs: a separate address space for each, and a system call interface. Everything else builds on this.
2. Loading programs from disk, and a way to write them in Rust.
3. Network: a driver for virtual machines, TCP/IP, then downloads.
4. Packages: install, update and remove programs, like `pacman`.
5. Tasks on all processor cores.
6. Real PCs: USB, partitions, HD Audio, and a way to install.
7. Larger AI work: more model families, longer conversations, and GPUs. NVIDIA's driver exists only for Linux and Windows, so IronMind will give the card to a small Linux virtual machine through the IOMMU and run the vendor's own driver there. Jobs send it whole steps, such as one token, through shared memory, and IronMind gives each job a GPU memory budget and a place in the queue. During development the Linux host plays that machine.
8. Other machines: an ARM64 build, for ARM PCs and Apple Silicon Macs through Asahi Linux's bootloader.
