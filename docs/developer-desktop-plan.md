# Developer desktop plan

24 December 2026. One reviewer (Claude) argued each council seat in turn, working from the source at `c998823` and from measurements on one laptop: Intel i7-9750H, 8 of 12 threads, QEMU with KVM in Docker in WSL2. It builds on the [interface and speed plan](interface-and-speed-plan.md), called *the first plan* here, and does not repeat what is decided there.

- **Measured** numbers come from this laptop. *Estimates* are arithmetic, and need their test before anyone quotes them.
- Commands marked **(new)** do not exist yet. Building them is part of the plan.
- Sizes, not dates: **S** one or two files, **M** a few, **L** a new crate.
- The brief's `wm/`, `shell/` and `compositor/` are files in `ui/` here, and `devtools/` is `sh/` and `tools/`. New crates come only when something outside the desktop needs them.

**Where the brief and the code disagree**

| The brief says | The code and the measurements say | What this plan does |
|---|---|---|
| The desktop takes about 4.1 MB; keep it under 8 MB of RAM | 4.1 MB is the *file*. Idle RAM is **24 MB at 1280×800 and 40 MB at 1080p** (measured). One 1080p picture alone is 7.9 MB | Under 8 MB **besides one picture of the screen**: 16 MB at 1080p |
| The language model runs in the kernel | It runs in ring 3 (`programs/src/chat.rs`) | Keep it there |
| Loading a model takes 0.7 s | 0.36 s | Goal stays 0.30 s |
| `iron build` builds Rust, C and JavaScript | **No compiler runs on IronMind today**, and the sandbox is about 14 times slower than native code | Build on a second machine first (3.5) |
| Clone and push with Git | There is no HTTPS, no Git and no `gzip` | HTTPS is a gate, not a detail (3.4) |
| Several monitors | The firmware gives one framebuffer | Not before a graphics driver |

## 1. Executive summary

**Three desktop moves**

1. **Keyboard first, for real.** The desktop knows 20 kinds of key and not one chord with the Windows key or Shift+arrow. Modifiers come first, then tiling, workspaces and one command line for everything.
2. **Redraw what changed.** Dragging a window with five open takes 12.1 ms per frame, and scrolling the terminal 11.6 ms with 17.2 at worst (measured). Together with the rest between frames, neither reaches 60 frames a second.
3. **Give back memory.** Four full pictures of the screen are kept. One is enough, which takes a 1080p desktop from 40 to 18 MB (*estimate*).

**Three tools that make people stay**

4. **An editor you can trust with your work.** Today's has no undo, no selection, no search, and refuses any file with a letter outside ASCII, Arabic included.
5. **`iron build`** on a machine that has the compilers, as if it were local.
6. **Review**: one screen for every change, whether yours, a tool's or an agent's.

**The one thing to ship first: held changes.** A sandboxed app, a tool or an agent never changes your files. It works on what looks like your files, and its changes wait. You read them, then accept all of them in one step or drop them. A prototype held 5,001 changed files in 26 to 40 ms and accepted them in **3 to 5 ms with a single commit**. Cutting the power at any write left all of the files or none, never some (measured, 2.6).

## 2. Desktop experience blueprint

### 2.1 Where things stand

| Measured at 1920×1080 | Median | Slowest |
|---|---|---|
| Open an app from the launcher, first full frame (host) | 7.1–8.8 ms | 7.7–12.5 ms |
| Drag a window, five open (host) | 12.1–12.2 ms | 13.2 ms |
| Scroll the terminal (host) | 11.6 ms | 16.3–17.2 ms |
| Type a letter, whole scene (host) | 5.9–6.3 ms | 10.3–11.8 ms |
| Type a letter, only its line (host) | 0.14–0.15 ms | 0.2–0.4 ms |
| QEMU start to shell prompt | 2.97 s | 3.06 s |
| Of that, IronMind itself | about 0.25 s | |
| Kernel heap when idle | 40 MB | |
| The same at 1280×800, and without a desktop | 24 MB, 7.3 MB | |

Host numbers come from two runs of 12 to 60 frames and leave out the 0 to 10 ms before a key is noticed and up to 20 ms of rest after a frame. So **apps already open well inside 150 ms**. The delays people feel are typing, dragging and scrolling. The rest of the boot is firmware and QEMU, so 3 seconds is met only just, and mostly not ours to improve.

### 2.2 Design system

Dark is the first plan's `ui/src/theme.rs`: ground `0B0D12`, `IRON F47B3C` for what you can act on, `MIND 3FE0F0` for a model at work, spacing in steps of 4, corners 6/10/12, motion 80/160/240/400 ms easing out. This plan adds what a developer's screen needs:

```rust
// Code, on WELL (07090D).            OKLCH (L C H)     contrast
pub const KEYWORD: Color = 0xC9A6FF; // 0.789 0.128 302    9.9
pub const STRING: Color = 0x8FD694;  // 0.812 0.116 146   11.6
pub const NUMBER: Color = 0xF2B84B;  // 0.817 0.140  80   11.1
pub const TYPE: Color = 0x7CC4FF;    // 0.796 0.111 245   10.6
pub const COMMENT: Color = 0x8A92A4; // 0.659 0.028 266    6.4
// Changes: the ground of a line. INK on them has at least 13.5, INK_3 at least 5.1.
pub const ADDED: Color = 0x10261C;   // 0.247 0.034 163   always with a "+"
pub const REMOVED: Color = 0x2E1518; // 0.233 0.041  13   always with a "-"
// Held: waiting for your yes. Used for nothing else.
pub const HOLD: Color = 0xB79CFF;    // 0.755 0.141 295    8.0 on PLATE
```

**Light and high contrast** are the same names with other values, chosen while running:

| | Dark | Light | High contrast |
|---|---|---|---|
| `GROUND` / `PLATE` / `RAISED` | `0B0D12` / `12151C` / `1A1E27` | `F1F3F7` / `FFFFFF` / `E8EBF1` | `000000` for all three |
| `INK` / `INK_2` / `INK_3` | `E9ECF2` / `A6ADBD` / `8A92A4` | `14171F` / `454C5C` / `5C6476` | `FFFFFF` for all three |
| `EDGE` / `CONTROL` | `2A303D` / `667085` | `CDD3DE` / `737C8F` | `FFFFFF` for both |
| `IRON` / text on it | `F47B3C` / `2A0F04` | `B34A12` / `FFFFFF` | `FFB38A` / `000000` |
| `MIND` / `HOLD` | `3FE0F0` / `B79CFF` | `0B6E7C` / `6A3FD0` | `7FF4FF` / `FFFFFF`, dashed |
| `GOOD` / `WARN` / `BAD` | `3CC8B4` / `F2B84B` / `FF6B5E` | `0B6B5D` / `8A5A00` / `B3261E` | `FFFFFF`, with a word |

In the light theme every text colour reaches at least 4.5 to 1 on `PLATE` and `RAISED`, and `CONTROL` 3.5 (computed). Code and change colours for light come with the light theme itself.

**Three signature motifs**

| Motif | Looks like | Means |
|---|---|---|
| **Held edge** (new) | A dashed `HOLD` line down the left side of a file, card or window | Its changes are not in your files yet |
| **Heat edge** | A 2-pixel line on top of a card, `EDGE` to `IRON` | Its part of the machine right now |
| **Budget rule** | A thin bar at the bottom: used, peak, limit | The kernel's own numbers |

*Why violet for held:* orange already means "act" and cyan "a model is working". Held is a state of its own, and the dashes carry it without colour. **Icons:** the 11 that exist, plus "held", "branch" and "test", at 24 and 56 pixels like the others.

### 2.3 Compositor

The pipeline is the first plan's: what changed becomes up to 8 rectangles, they are merged, the scene is drawn clipped to them, compared with the screen, and only differences are copied. Three changes for a working day:

- **Dragging:** two rectangles, where the window was and where it is. Windows behind it are drawn only there. Goal 5 ms (*estimate*: a window's area draws in 1.5 ms today).
- **Scrolling:** move the pixels already on screen, then draw only the new lines. Goal 2 ms.
- **Memory:** `glass` and `wallpaper` are full pictures; keep both at a quarter of the width and height (0.5 MB each). `shown` becomes one 64-bit hash for each run of 64 pixels (0.25 MB). 40 → 18 MB at 1080p (*estimate*). The goal of 16 MB also needs 2 MB from the system's own 8.5 MB, and nobody has looked yet at what those are.

| One frame at 60 per second | Budget |
|---|---|
| Events and layout | 1 ms |
| Drawing | 3 ms |
| Compare and copy | 2 ms |
| Free for jobs | 10.6 ms |

**Isolation.** The compositor stays in the kernel and draws only from kernel state. A sandboxed or ring-3 app sends a checked list of cards (first plan, 2.5) and never gets a pixel buffer, a pointer into the kernel, or a look at the screen. No new `unsafe`. *Why not shared memory:* it saves a copy of at most 64 KB and costs a second set of rules about who may change what, and when.

### 2.4 Window manager

**Tiling with one main window, floating when asked.** New file `ui/src/tiles.rs`: a function from (area, number of windows, split) to rectangles, with no state, so that tests can try every case.

```
tiles(area, n, split):
  n = 1            → the whole area
  otherwise        → the first gets `split` of the width (60%), the rest share a column
  a window below its least size → the column turns into tabs, one shown at a time
  gaps of 8, never overlapping, every pixel of the area belongs to one window or a gap
```

*Why not splits inside splits, as in i3 or Hyprland:* you have to think about the tree. A main window with a column beside it covers code with a terminal, and tabs cover the rest.

```
            Super+F               Super+Space
 FULL  ◄──────────────►  TILED  ◄──────────────►  FLOATING ──drop at an edge──► SNAPPED
                           │                          ▲                            │
                           │ Super+M                  └───────── drag away ────────┘
                           ▼
                        HIDDEN ──Super+Tab or the command line──► back where it was
```

**Workspaces** 1 to 9, one folder each. Changing workspace changes the folder that new terminals, `iron` and Review work in. Layout, open files and folder are saved in `~/.config/desk` when something changes, at most once every 5 seconds, and come back after a restart. Terminal history comes back; running programs do not, and the window says so.

**Several monitors** need a graphics driver. The saved layout has a screen number from the start, always 0 today. Nothing else is built for them.

**Keys.** One rule: **Super is for the desktop, Ctrl for the app, Shift makes it go backwards or move things.** `Key` in `ui/src/lib.rs` gets modifiers, and Super acts when it is released, since today it opens the launcher when pressed. In a virtual machine the host keeps Super for itself, so holding Caps Lock does the same there.

| Keys | Does | Keys | Does |
|---|---|---|---|
| `Super` | Command line | `Ctrl+S` | Save |
| `Super+Enter` | Terminal here | `Ctrl+Z`, `Ctrl+Shift+Z` | Undo, redo |
| `Super+E`, `Super+D` | Editor, Files | `Ctrl+C`, `X`, `V` | Copy, cut, paste. In the terminal with Shift |
| `Super+R` | Review | `Ctrl+F`, `Ctrl+H` | Find, replace |
| `Super+B` | Build Board | `Ctrl+P` | Open a file by name |
| `Super+A` | Agent Deck | `Ctrl+D` | Select the next same word |
| `Super+arrows` | Move the focus | `Ctrl+/` | Comment lines |
| `Super+Shift+arrows` | Move the window | `Ctrl+Space` | Ask the model for this line |
| `Super+1` … `9` | Workspace | `F8`, `Shift+F8` | Next, previous error |
| `Super+Shift+1` … `9` | Send the window there | `Tab`, arrows | Next control, move inside it |
| `Super+F`, `M`, `Q` | Full, hide, close | `Escape` | One step back, always |
| `Super+Space` | Tiled or floating | `Alt+Shift` | English or Arabic keys |
| `Super+-`, `Super+=` | Change the split | `Super+/` | Show every key for this screen |

### 2.5 Shell

```
┌ 1 2 [3] 4 │ ironmind · main ±4 │        │ ● qwen 0.5B 36 t/s │ ▓▓░ 1.1/1.7G │ ◧ 2 held │ ع │ 14:07 ───┐
│                                                                                                       │
│   the workspace                                                                                       │
└───────────────────────────────────────────────────────────────────────────────────────────────────────┘
```

- **One panel, 28 pixels, at the top.** No dock: it takes 84 pixels and shows what the command line finds faster. From the left: workspaces, folder with branch and changed files, model with speed, memory of all jobs, held changes, keyboard language, time. Each part opens its screen.
- **Command line** (`Super`): one field. A name opens an app or a file, `>` runs a command, `?` asks the model, `@` picks a machine. Enter acts, Tab completes. It extends today's launcher, which already runs unknown words in the terminal.
- **Notices:** one line at the top right for 5 seconds, kept in a list. Only three things may interrupt: a job was stopped, changes are waiting, a build changed between good and broken.
- **Quick settings:** theme, contrast, motion, sound, keyboard, network. Six rows, no pages.

**Interaction rules.** One thing has the focus, shown by a 2-pixel `IRON` outline. Opening a window from the keyboard moves the focus to it. **Nothing else may ever take the focus**, no notice, finished build or agent. The mouse can do everything as well; the wheel scrolls what is under the pointer. No gestures or pen: nobody here has a device to test them on.

### 2.6 The bet: held changes

**What you do**

```
$ try iron fix tests              an agent, a script or an app works on your files
  3 files changed, held as "iron fix tests"        accept · review · discard
$ review                          read the changes, take out what you do not want
$ accept                          all of it, in one step
```

**What happens underneath.** IronMind's file system never overwrites live data. New contents go to free blocks, then a new file table takes effect in one write. A held change is simply the first half: contents are on disk, and nothing in the table points at them. The job sees its own changes laid over the live files. Everyone else sees nothing. *Accept* adds all entries and commits once.

| Prototype in a copy of the `fs` crate, on a RAM disk | Measured |
|---|---|
| Hold 5,001 files of 6 KB | 26–40 ms |
| Accept all of them, one commit | 3.0–4.7 ms |
| Written per file | 8 KB, against 45 to 238 KB when each file commits alone |
| Writing 5,000 files the way it works today | about 1.6 s |
| A live file changed in the meantime | Refused, with the name of the file |
| Power cut before, between and after the 42 writes for 40 files (43 cases) | 42 times none of the files, once all, never some |

The third row is also a finding about today's system: **every file written rewrites the whole file table**, so 5,000 files write about 850 MB. `cp -r`, unpacking and `git clone` need the same single commit.

**Rules**

- Sandboxed apps, agents and `iron` tools are always held. Your own shell, editor and Files window write directly, as now.
- A job can never accept its own changes. Only a key press in Review or your own shell can, with *your* rights to each file.
- If a live file changed after the job first read or wrote it, accept stops and shows both versions. Nothing is merged silently.
- Held blocks count against the disk and a limit for each job (256 MB unless said otherwise). In the first version a restart drops held changes, and the panel says how many there are before it shuts down.
- **It covers files, nothing else.** A message sent over the network cannot be taken back, so the network is a separate permission, off by default.

**Is it new?** The idea has relatives, and they should be named. [`try`](https://github.com/binpash/try) does this for one command on Linux, using overlays. [YoloFS](https://arxiv.org/html/2604.13536), a research file system for Linux, holds what coding agents change and lets them look back at it. Three searches found no operating system that ships with it, on for every sandboxed app, with one commit that a power cut cannot split. That is not proof that none exists. The claim to make is the narrow one: *on IronMind, apps ask before they change your files, and yes means all or nothing.*

**The benchmark that has to back it, `tools/held.py` (new)**

1. A job changes 5,000 files. Until accept, `find` and `sha256sum` over the live folder give the same output as before.
2. Accept takes under 50 ms in the virtual machine, on its disk.
3. The machine is stopped at 100 random moments during accept. After each start: all files or none.
4. The same on Linux with `try` and ext4, for the time and for the stopped machine, reported whichever way it comes out.

If step 3 fails once, the feature does not ship.

### 2.7 Three screens

**Workbench** (`Super+E`), where the day happens.

```
┌ src/lib.rs ● ───────────────────────────────────┬ terminal ─────────────────────┐
│ 41   fn accept(&mut self) -> Result<usize> {    │ $ iron test                   │
│ 42       for (path, base) in &self.held {       │   57 passed, 1 failed  1.9 s  │
│ 43 ▌         if self.now(path) != *base {       │   lib.rs:43 left 2, right 3   │
│ 44               return Err(Error::Changed);    ├ problems ─────────────────────┤
│                                                 │ ▸ lib.rs:43  assertion failed │
└ main ±4 ── 43:15 ── rust ── ● model ready ──────┴───────────────────────────────┘
```

Editor as the main window, terminal and problems beside it. `F8` jumps from problem to line. A result in the terminal with a file and line is a link: Enter opens it.

**Review** (`Super+R`), every change in one place: held changes from jobs, and your own since the last commit.

```
┌ Review ───────────────────────────────────────── 3 files · +18 −4 ┐
│ ┆ iron fix tests   held      │  lib.rs                            │
│ ┆ ▸ lib.rs         +12 −3    │  42       for (path, base) in …    │
│ ┆   tests.rs       +6        │ -43           if self.now(path)    │
│   your changes               │ +43           if self.now(path)?   │
│     README.md      +1 −1     │                                    │
├ A accept all · Space take or leave a part · X discard · C commit ─┤
└───────────────────────────────────────────────────────────────────┘
```

Up and Down move by part, Left and Right by file. Discard can be undone for 10 minutes. There is no "always accept".

**Build Board** (`Super+B`), one row per project: last result, time, a line of the last 20 times, what is running and where. Enter opens the first problem in the Workbench. `W` turns watching on or off. A row turns `BAD` only when a build breaks, not while it runs.

The **Agent Deck** stays as the first plan has it. A card whose agent holds changes gets the held edge, and Enter on it opens Review.

## 3. Developer tool suite

Built-in tools are part of the desktop and draw directly. Everything else runs in the sandbox or in ring 3. Memory is the tool's own, without the files it has open; the numbers are budgets to test against, not measurements.

| Tool | Where it runs | Memory | First frame | Serves workflow |
|---|---|---|---|---|
| Terminal | Desktop; each shell has its own memory | 2 MB | 50 ms | 1, 3, 7 |
| Editor | Desktop; parsing a file cannot stop the system (3.2) | 4 MB + 3× the file | 50 ms | 2, 4, 8 |
| Files | Desktop | 1 MB | 50 ms | 2 |
| Review and Git | Screen in the desktop, Git in the sandbox | 8 MB + 32 MB job | 100 ms | 2, 5 |
| `iron` | A shell command, and a build machine | 2 MB | 20 ms | 2, 3, 8 |
| Packages | A shell command; unpacking in the sandbox | 2 MB + 32 MB job | 20 ms | 6 |
| Assistant | Ring 3, the loaded model | the model | 50 ms | 4, 5, 10 |
| Monitor | Desktop | 1 MB | 50 ms | 9 |
| Inspector | Desktop | 1 MB | 50 ms | 7 |

### 3.1 Terminal

**Today:** colours in 16, 256 and 24 bits, history, completion, 3,000 lines, a shell with 130 commands. It is a list of lines, not a grid: no moving the cursor, no second screen, no selection. Programs that draw their own screen cannot work.

- **Model** (new `ui/src/grid.rs`): a grid of cells for what is visible, and history as text with runs of style, 10,000 lines in at most 2 MB. A "PTY" is a pair of byte queues, a size, and a flag for raw keys, all of which the session almost has (`shell_send`, `shell_take`).
- **Coverage:** cursor movement, scroll regions, second screen, bracketed paste, titles, mouse reports, synchronized output. *Why this list:* it is what `less`, an editor over the network and a progress bar use. Goal: the first 6 screens of `vttest` match.
- **Knows its commands:** each command, its output, result and time are one block. Jump between blocks, copy one, run it again. The shell is ours, so it needs no setup.
- **Several at once:** the window manager's tiles, instead of a second system inside the terminal.
- **Ligatures: no.** They need a shaping engine, hide what the file contains, and serve no workflow.
- **Speed:** a key within the 4 ms budget; 100 MB of text in 1 s without missing a frame, since only the last screen is drawn.

### 3.2 Editor

**Today:** one file up to 256 KB, ASCII only. No undo, selection, copy, search or colours. **This is the first thing to fix**, because losing work ends trust.

- **Text** as a list of lines with an undo list of changes, as now with one addition. *Why not a rope:* a list of lines handles 100,000 lines, and typing in a line touches one of them. Look again if a 10 MB file takes over 16 ms per key.
- **First version (S to M):** any UTF-8, undo, selection, copy, find, 4 MB files, several files as tabs, and saving that refuses to overwrite a file someone else changed.
- **Colours:** a small scanner per language for comments, strings, numbers and keywords, for Rust, C, Python, JavaScript, TOML and Markdown. About 300 lines in safe Rust that remember one state per line. *Why not tree-sitter now:* it is C code, and its grammars would sit in the kernel. In the sandbox it is possible later, if folding and "select this function" are missed.
- **Language server:** `rust-analyzer` cannot run here. It runs on the build machine, and the editor talks to it over the same connection as `iron build`. The editor needs four things from it: problems, go to definition, hover and completion.
- **Several cursors:** `Ctrl+D` for the next same word. No column mode.
- **Isolation:** the editor's own code is safe Rust, but it runs in the kernel. Files are untrusted: random bytes go through the scanner in `cargo test`, a line is cut for colouring at 10,000 characters, and nothing recurses.

### 3.3 Files

Files keeps its list and gets a tree, `Ctrl+P` over all names, rename, and delete with undo. A held file shows the held edge. The file table is in memory and sorted, so looking through 20,400 names takes 0.63 ms (measured earlier). **Goal: 100,000 files, first answer within 16 ms.** Delete with undo is the same mechanism as held changes: blocks stay taken for 10 minutes.

### 3.4 Git

**Git needs three things that are missing**, in this order:

1. **Unpacking** (`miniz_oxide`, no standard library needed) and SHA-1. Then local work is possible: `status`, `diff`, `log`, `add`, `commit`, `branch`.
2. **One commit for many files** (2.6). Without it, a clone writes the file table once per file.
3. **HTTPS.** [`rustls` can work without the standard library](https://docs.rs/rustls/latest/rustls/unbuffered/index.html), but it needs somebody's cryptography underneath, and the pure Rust one [warns against real use](https://docs.rs/crate/rustls-rustcrypto/latest). **Gate:** no `push` with a password or token before a maintained provider builds for IronMind and certificate checks pass bad-certificate tests. Until then clone and push go through the build machine, which has Git and your login already.

Git runs as a sandboxed app of our own on held changes, with SHA-1 repositories, and without submodules or large file storage. Conflicts open in Review, three versions side by side, and one key takes ours, theirs or both. The branch map is `log --graph` with keys: Enter shows a commit, `B` branches from it. **Goals for 10,000 files:** `status` under 50 ms, using sizes and checksums the file system already has; one file's diff under 16 ms.

*Why not port `git`:* it starts many small programs and expects much of Unix. *Why not an existing Rust library:* those we know of expect the standard library with real files. That can be tried in the sandbox once it has files (section 4), and should be, before writing our own network part.

### 3.5 `iron`: build, run, test, watch

The honest position: IronMind runs WebAssembly and Windows console programs, and no compiler has been tried on it. The same small loop took 53 ms natively and 760 ms in the sandbox as the kernel builds it (measured). A 10-second build would take over two minutes. So there are three steps, each useful without the next:

| Step | How | What you get | Stop if |
|---|---|---|---|
| **A. Build machine** | A small program on a Linux or WSL PC (`tools/iron-host`, new). `iron` sends changed files by content, runs the real `cargo`, `cc` or `npm`, and brings back output and result | Rust, C and JavaScript with their real compilers | Sending costs over 100 ms on top of the compiler |
| **B. A C compiler at home** | Try a small Windows console compiler such as TinyCC on the `.exe` support that already runs MSVC programs | C without a second machine | It needs over 20 missing Windows functions |
| **C. Rust at home** | `rustc` [has been run as WebAssembly](https://github.com/bjorn3/browser_wasi_shim) in a browser. It would need files, threads and native speed here | No second machine at all | `hello` takes over 5 s |

```
iron build                 find Cargo.toml, package.json, Makefile or *.c, and do the usual thing
iron run [-- arguments]    build, then run the result here, sandboxed, with changes held
iron test [name]           run tests, list failures as file:line
iron watch [test]          the same after each save
iron host add <machine>    choose where to build
```

- **No configuration** until needed. An `iron.toml` with one line per command is for projects that differ.
- **What is sent:** names and checksums first, then only missing contents. The other side keeps its `target` folder, so incremental builds stay incremental.
- **Watching costs nothing:** the kernel knows each commit of the file table, so `watch` sleeps until one touches the folder. 50 ms of quiet starts a build, and a new save stops the one that runs.
- **Trust:** the build machine gets a key of its own, not the team's. A team key lets its holder run commands on every machine, and a build machine runs strangers' build scripts.
- **What comes back** is WebAssembly or an `.exe`. It runs in the sandbox or ring 3 like anything else.

### 3.6 Packages

`iron add <name>`, `iron remove`, `iron update`, `iron back`. Details in section 4. A package is one app or tool, no dependencies between packages. *Why:* WebAssembly programs contain what they need, and solving versions is the hardest part of every package manager. The first ten: `git`, `rg`, `jq`, `qjs` for JavaScript, `sqlite`, `fmt` tools and a Markdown reader, each only if it runs unchanged as WASI.

### 3.7 AI in daily work

The default model has half a billion parameters. It is fast and often wrong. So it **suggests, never acts**, and each feature has to earn its place in a test of 20 real tasks. The numbers come from 36.7 tokens/s for answers and about four times that for reading (*estimate*).

| Feature | Trigger | What you see | Budget | When slow or absent |
|---|---|---|---|---|
| **Finish this line** | `Ctrl+Space`, never by itself | Grey text; Tab takes it, Escape drops it | First word 0.5 s, line 1.0 s | After 1.5 s it gives up silently. Words from the file still complete |
| **Explain** | `??` after a failed command | Three lines under the command | First word 0.5 s | The command's `help` text |
| **Fix a test** | `iron fix <test>` | A held change in Review | 15 s | "No fix found", nothing held |
| **Read a diff** | `?` in Review | Notes beside lines, no verdict | First note 2 s | Review works without it |
| **Commit message** | `C` in Review | A draft in the field, selected | 1.5 s | A list of changed files |
| **Write a test** | `iron fix --test <function>` | A held change | 15 s | Nothing held |
| **Ask** | `Super`, then `?` | Agent card on the Deck | First word 0.5 s | Says which model to load, and where |

- **Fix a test** is where held changes pay: the agent edits, runs the test on its held files, reads the failure and tries again, at most three times. Only a change that passes the test it was given is shown as passing.
- **Reading is the slow part.** 500 tokens of file take about 3.5 s (*estimate*). The model therefore keeps the open file read, and a request reads only what changed since, at most 64 tokens.
- **Privacy:** the model runs on this machine. Nothing leaves it. If a request goes to another machine of your team, the card shows that machine's name before the first word. There is no cloud service and no setting for one.
- **Gate:** a feature stays off until its suggestion is usable in 10 of 20 tasks (`tools/assist.py`, new). A larger model may pass where this one does not, and the shelf shows which features each model has passed.

### 3.8 Monitor and logs

One list of jobs with kind of wall (`kernel`, `ring 3`, `sandboxed`), memory now, peak and limit, processor time, held files and last line of output. Enter shows the whole output, `K` stops, `+` raises the limit for the next start. System messages are one more row. It replaces today's Monitor, and `ps`, `top` and `free` show the same numbers.

### 3.9 Sandbox inspector

Start an app with `iron run app.wasm` or from Files. The inspector shows what it asked for, what it got, each call it made with counts, memory over time, and its held files. A refused call is one line in red with the permission that would allow it. **It answers the question every sandbox raises: why does this not work?** The numbers come from the host functions in `wasm/src/lib.rs`, 14 today, so counting is one line in each.

## 4. App platform and capability model

**Today** a WebAssembly app gets arguments, text output, a clock and random numbers. No files, input, network or windows.

**The manifest**, one file `app.toml` next to `app.wasm`:

```toml
name = "notes"
version = "1.2.0"
run = "notes.wasm"
memory = "16M"

[can]
window = true
files = ["~/notes"]              # read; changes are held
network = ["api.example.org:443"]
model = true

[why]                            # shown when asking, in the author's words
network = "Copies your notes to your own server"
```

| Capability | Means | Asked |
|---|---|---|
| `window` | Show cards, get keys while it has the focus | Never |
| `files = [folder]` | Read a folder. Writing is always held | At install |
| `files.direct` | Write without holding, for a database or a cache | Each folder, with a warning |
| own folder | `/apps/data/<name>`, direct, 64 MB | Never |
| `network = [host:port]` | Only these | At first use, by name |
| `model` | Ask the loaded model, share ×1 | At first use |
| `clipboard` | Read it. Writing needs no permission | Each time, unless pasted with `Ctrl+V` |
| `jobs` | Start other apps with at most its own rights | At install |

Rules: an unknown capability stops the install, never a silent pass. No capability is ever added by an update without asking. There is no "everything". Root's rights are not a capability.

**Asking**

```
┌ notes wants to use the network ─────────────────────────────┐
│ To: api.example.org, port 443                               │
│ "Copies your notes to your own server"                      │
│                                                             │
│ [ Not now ]    Only this time    While installed            │
└─────────────────────────────────────────────────────────────┘
```

The kernel draws it, so an app cannot draw a false one over it. "Not now" has the focus. Keys typed in the first 500 ms are ignored, so that a key meant for the editor cannot say yes. The app gets "not allowed" and goes on.

**WebAssembly or native?**

```
Is it written for IronMind or portable?  ── yes ─► WebAssembly
                 │ no
Is it a Windows console program?         ── yes ─► ring 3, own memory, changes held
                 │ no
Does it need the processor's full speed? ── yes ─► ring 3 through the rt crate, signed by you
                 │ no
                 └─► it does not run here yet, and the message says so
```

**Making the sandbox faster.** The interpreter has a mode about three times faster (250 ms against 760, measured on the host). The kernel cannot use it, because its calls between instructions do not reliably become jumps when built for UEFI and then overflow the stack. First try: build only the interpreter for a target with other calling rules, as a ring-3 program. That is also a second wall around it. Compiling ahead of time comes after that. [Wasmtime can run compiled modules without a standard library, but cannot compile them there](https://docs.wasmtime.dev/stability-platform-support.html), so code would come from elsewhere, and *that* is only acceptable inside ring 3.

**Install, update, go back**

1. Fetch the index and the package. Check size, SHA-256 and signature before unpacking.
2. Unpack in the sandbox into a held change under `/apps/<name>/<version>/`.
3. Show name, author and capabilities. Yes accepts the held change: **an install is complete or did not happen.**
4. An update is a new version beside the old one, and one line, `current`, changes with it. `iron back <name>` changes that line back. The last two versions stay.
5. `iron.lock` in a project lists name, version and SHA-256, so another machine gets the same bytes. `iron fetch` fills `/apps/cache`, and with that everything works offline.

**Signatures:** Ed25519, one key per author, remembered at the first install. A new key for a known name stops the update and says why. The index is signed too, by a key in the system image, with a date, so an old index is noticed after 30 days. *Why not certificates:* no authority exists for this, and a remembered key catches the case that matters, a stolen account.

## 5. Developer workflows

*Now* says what happens today. Times start at the key press and leave out the network.

| | Workflow | Commands or keys | Now | Target |
|---|---|---|---|---|
| 1 | Start, open a terminal, run something | Power, `Super+Enter`, `ls` | Works. Start 3.0 s in QEMU | Start 3 s, terminal 50 ms, `ls` 30 ms |
| 2 | Clone, edit, test | `git clone <url>`, `Ctrl+P`, edit, `Ctrl+S`, `iron test` | No Git, no compiler | Open a file 50 ms; results 100 ms after the compiler ends |
| 3 | Build Rust again after a change | `iron build` | No | `cargo`'s own time + 100 ms |
| 4 | Repair a failing test with the model | `iron fix <test>`, `Super+R`, `A` | No | First held change 15 s, accept 50 ms |
| 5 | Review, commit, push | `Super+R`, `Space`, `C`, Enter, `git push` | No | Review of 100 files 100 ms, commit 50 ms, message 1.5 s |
| 6 | Install a tool | `iron add jq` | No | 1 MB package 300 ms after download |
| 7 | Run a sandboxed app | `iron run app.wasm` | `app hello --wait` works, 17.7 ms | 10 ms, plus the question if it needs one |
| 8 | Rebuild on save | `iron watch test` | No | Starts 60 ms after the save |
| 9 | Look at a job against its budget | `Super+M`, or `ps` | Works: `ps` shows memory and limit | Screen 50 ms, fresh every second |
| 10 | Start an agent on another machine | `Super`, `@node2 ? why is this slow` | `tell node2 ask …` works; the command alone takes 27–59 ms | Card in 50 ms, command there in 20 ms |

**The daily bar:** a person who did not write IronMind works on IronMind's own `sh` crate for one day, from clone to push, without touching the mouse for 9 of 10 steps, and keeps a list of each time they reached for another computer. The list is the next plan.

## 6. Performance and smoothness budgets

| | Now | Target | Check |
|---|---|---|---|
| Key to framebuffer, 1080p, median | about 13–18 ms | 4 ms | `tools/keys.py` (new) |
| The same, slowest of 100 | up to about 48 ms | 16 ms | the same |
| Dragging, five windows, drawing | 12.1 ms | 5 ms | `cargo run --release -p ui --example frames` (new) |
| Scrolling, drawing | 11.6 ms, 17.2 at worst | 2 ms, 5 at worst | the same |
| Frames later than 16.6 ms in a one-minute script | not measured | 0 of 3,600 | `frames 60` in the shell (new) |
| Open terminal, editor or Files, drawing only | 7.1–8.8 ms | 50 ms from key to screen | `tools/keys.py open` (new) |
| Open a 1 MB file | refused | 50 ms | the same |
| Start to prompt in QEMU | 2.97 s | 3 s | `tools/boot.py` (new) |
| Idle kernel heap, 1080p | 40 MB | 16 MB | `mem` |
| Idle kernel heap without a desktop | 7.3 MB | 7 MB | `mem` on a node |
| System file | 4.1 MB | 6 MB | `ls -l esp/EFI/BOOT` |
| Load the 0.5B model | 0.36 s | 0.30 s | `tools/race.py` |
| First word for `Ctrl+Space` | 0.10 s for a short question | 0.5 s with a file | `tools/assist.py` (new) |
| Accept 5,000 held files | 3–5 ms on a RAM disk | 50 ms on the machine's disk | `tools/held.py` (new) |
| 5,000 small files with `cp -r` | about 1.6 s on a RAM disk (*estimate*) | 0.2 s | `time cp -r` |

**Late frames.** The desktop notes when a frame should have been ready and when it was, with the reason: *drawing*, *waiting for the disk*, or *no processor*. The last 256 stay in memory and `frames` prints them. In tests, one late frame in the script is a failure.

**Memory per app** is a limit, not a wish: each tool in section 3 opens, does its workflow and closes 100 times, and the heap must end within 64 KB of where it began.

## 7. Phased roadmap

Every phase also needs all 62 system checks and all unit tests to pass, and one chat no more than 1% slower. Way back in each phase: the old path stays behind one constant until the gate has passed twice, then it is deleted.

| Phase | Enter when | Work | Leave when | Way back |
|---|---|---|---|---|
| **0 Measure** (S) | Now | `frames`, `tools/keys.py`, `tools/boot.py`, names for every big block in `mem` | Two runs agree within 15%, and each row in section 6 has a number | Nothing to undo |
| **1 Desktop** (M) | 0 | Changed rectangles, scrolling by moving pixels, one screen picture, 1 ms tick; modifiers; tiles, workspaces, panel. **Alongside, in `fs/` only: one commit for many files, then held changes** | Drag ≤ 5 ms, key ≤ 4 ms, idle ≤ 18 MB; `held.py` steps 1 and 3 pass | Whole-screen drawing; floating windows |
| **2 Design system** (M) | 1 | `theme.rs`, three themes, command line, the 20 widgets below | No colour outside `theme.rs`; contrast test passes for all three | Dark only |
| **3 Core apps** (L) | 1; best after 2 | **Editor first**, then terminal grid, then Files; `try`, `accept`, `discard` in the shell | A day of editing without lost work; 6 `vttest` screens; 100 openings leak nothing | The old terminal |
| **4 Developer tools** (L) | 3, held changes | `iron` with a build machine, Review, local Git, then HTTPS and packages | Workflows 2, 3, 5, 6 and 8 in their times | Git through the build machine |
| **5 AI at work** (M) | 4 | The features of 3.7, one at a time, each behind its gate | 10 of 20 tasks for each feature that is on | That feature stays off |
| **6 App platform** (L) | 2, held changes | `panel` toolkit, WASI files on held changes, manifest, questions, inspector, faster interpreter | 10 million broken inputs do no harm; an app without a permission gets nothing in 1,000 tries | Apps with text output only |
| **7 Polish** (M) | 3 to 6 | Arabic review, reduced motion, `read` for screen readers, swarm map | The daily bar in section 5 | – |

Phase 5 needs only Review and `iron test` from phase 4. Phase 6 needs nothing from 4 or 5, so two people can split there. **If only one thing is finished, it should be phase 3's editor and phase 1's held changes.**

**The 20 widgets,** each used by a screen or tool above: text, code view, field, button, chip, list, tree, table, tabs, split, card, meter, small line chart, diff view, notice, question, command line, menu, key hint, token stream. A complete app in 23 lines is in the first plan, 2.5. Layout is rows and columns that share free space by weight. State belongs to the app, and widgets keep only focus, cursor and scroll position. Reloading while you work: `iron watch run` starts a sandboxed app again on save, and the window stays where it is. An app's own state survives only if the app writes it down.

**Accessibility and languages** are gates, not a phase: every widget has a role, a name and a state from its first version, works from the keyboard, mirrors for Arabic, and has no text in the code that is not in the table of `ui/src/arabic.rs`. Code, paths and the terminal stay left to right. There is no speech synthesizer, so do not claim a screen reader: `read` prints what has the focus to the serial line, where a braille display or another machine can use it.

## 8. Risks

| What could go wrong | What shows it | Gate | Way back |
|---|---|---|---|
| **Accept loses or mixes files** | `held.py`, step 3; a test that cuts the power after every write | One failure stops the release | Held changes off, apps read only |
| **People press accept without reading** | Time between opening Review and accept, on your own machine only | None: this is a fact about people | Show the riskiest first: deletions, scripts, files outside the project |
| **Free blocks run out under held changes** | A test that fills the disk with them | Live writes must still work with 5% kept free | Oldest held change asks to be dropped |
| Partial drawing leaves old pixels | A test that draws each step both ways and compares | 0 pixels | Draw the whole window |
| Editor bug stops the system | Random files and keys in `cargo test` | 10 million without a panic | Editor as a sandboxed app, once windows exist |
| The build machine is taken over | – | Its key can only build; results run sandboxed | `iron host remove` |
| HTTPS accepts a bad certificate | Tests: expired, wrong name, unknown issuer | All refused | No HTTPS |
| Memory creeps up | `mem` after start, in `test.py` | 18 MB at 1080p after phase 1 | Undo the change that did it |
| The plan is too large | Phase 3 not done when the first plan's phase 2 is | Drop phase 7, then 6, before the editor | – |
| A number flatters IronMind | Raw output is read; turns alternate; `docker ps` is empty | – | Throw the run away |

## 9. Council dissent log

**Hold everything, or only agents?**
*For everything (App platform):* a rule without exceptions is one people can trust.
*Against (DevEx):* if saving a file in the editor needs an accept, people will turn it off by lunch.
*Call:* held for programs, direct for your own hands. Shell, editor and Files write at once.

**Shared memory for app windows?**
*For (App platform):* games, video and a browser need pixels.
*Against (Compositor):* none of the ten workflows does, and lists get themes, Arabic and screen readers for free.
*Call:* lists only. Ask again when a real app cannot be made with them.

**May the assistant take the focus when it is done?**
*For (AI workflow):* a finished fix nobody notices is wasted.
*Against (Terminal, Input):* the next key you type would go to the wrong place.
*Call:* never. A number in the panel and one notice.

**Who watches files, editor or build runner?**
*For the editor:* it knows when you save.
*For the runner:* `git checkout` and accepted changes matter too.
*Call:* neither. The file system announces commits, and both listen. An accepted change is one event, not 5,000.

**Compile here, or elsewhere?**
*For here (Strategist):* an operating system that cannot build itself is a guest.
*For elsewhere (Build runner):* a sandbox 14 times slower makes every build a coffee break.
*Call:* elsewhere now, said openly. TinyCC is a small experiment, not a phase.

**Drop the dock and the glass?**
*For keeping (Visual identity):* the glass desktop is what people see first, and it is liked.
*For dropping (Performance):* glass and wallpaper are 16 MB of the 40 and make every frame a full one.
*Call:* the wallpaper stays, at a sixteenth of its memory. Panels are flat, so moving things stays cheap. The dock goes only after a week of use shows that the command line replaces it.

**Held changes, or the screen as scheduler: which is *the* idea?**
*For the scheduler (AI workflow):* closer to what the kernel is good at.
*For held changes (DevEx):* useful on the first day with one app, and the core works in a prototype.
*Call:* held changes ship first. The Agent Deck then shows both: size is speed, a dashed edge is work waiting for you.

## 10. Week 1

In this order. Each ends with a commit whose tests pass. The owner is a council seat, for a small team to divide.

| | Task | Files | Owner | Done when |
|---|---|---|---|---|
| 1 | Timing for typing, opening, dragging and scrolling | new `ui/examples/frames.rs` | Performance | Prints the table in 2.1, two runs within 15% |
| 2 | `mem` names every block over 1 MB | `kernel/src/shell.rs`, `kernel/src/memory.rs`, `ui/src/desktop.rs` | Performance | The parts add up to the total within 1 MB |
| 3 | A test that draws each step whole and in parts and compares. See it fail with a rectangle one pixel short | `ui/src/desktop.rs` | Compositor | Red, then green |
| 4 | A list of changed rectangles instead of `dirty: bool`: typing, tokens, dragging | `ui/src/desktop.rs`, `kernel/src/desktop.rs` | Compositor | Typing ≤ 0.5 ms, dragging ≤ 5 ms on the host |
| 5 | `glass` and `wallpaper` at a quarter of each side | `ui/src/wallpaper.rs`, `ui/src/canvas.rs` | Compositor | 15 MB less in `mem` at 1080p; screenshots looked at |
| 6 | Keys with modifiers; Super acts on release; Caps Lock as Super in a virtual machine | `ui/src/lib.rs`, `kernel/src/input.rs`, `kernel/src/usb.rs` | Input | `Super+Enter` and Shift+arrows arrive from both keyboards |
| 7 | Editor: UTF-8, undo, selection, copy, find; refuse to overwrite a newer file | `ui/src/files.rs` → new `ui/src/editor.rs` | Editor | 100,000 random keys, then undo all, gives the first text; an Arabic file survives a save |
| 8 | One commit for many files, used by `cp -r` and `mv` | `fs/src/lib.rs`, `kernel/src/storage.rs`, `sh/src/files.rs` | Files and Git | 5,000 files write the table once |
| 9 | Hold, accept, discard in the file system, with the power cut test | `fs/src/lib.rs` | App platform | All or none after every write; a changed file is refused; blocks come back after discard |
| 10 | `try`, `review`, `accept`, `discard` for one shell command | `kernel/src/storage.rs`, `kernel/src/shell.rs`, `sh/src/info.rs` | Shell | `try rm -r docs`, then `ls docs` still lists it, and `accept` removes it |

Tasks 1 to 6 are one line of work and 7 to 10 another, so two people can start on the same day. Alone, begin with 1, 7 and 9.

**Not checked for this plan:** real PCs, disks other than a RAM disk for held changes, any compiler on IronMind, `rustls` built for UEFI, the quality of the 0.5B model on real tasks, and whether other systems have held changes that three searches missed.
