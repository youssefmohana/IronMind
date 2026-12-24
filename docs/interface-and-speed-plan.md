# Interface and speed plan

24 December 2026. One reviewer (Claude) argued each council seat in turn, working from the source at `f4f2cc7` and from measurements on one laptop: Intel i7-9750H, 8 of 12 threads, QEMU with KVM in Docker in WSL2, Qwen2.5-Coder 0.5B. It continues the [council report](council-report.md) and does not repeat its reasoning.

- **Measured** numbers come from this laptop. Runs vary by about 10%, and screen timings by more.
- *Estimate* marks arithmetic from measured numbers. Do not quote one until its test has run.
- Work has sizes, not dates: **S** touches one or two files, **M** a few, **L** a new crate or a change of design.

**What the brief had out of date**

| The brief says | The code and the measurements say |
|---|---|
| The model engine is fused into the kernel | It runs in ring 3 (`programs/src/chat.rs`). Keep it there |
| Loading takes about 0.7 s | 0.36 s since `f4f2cc7` |
| The 1/64 heap share limits models | Models live in the job's own memory. The heap never holds them |
| Agents scale to 32–56 | `agents` stops at 8. 56 is the limit for *jobs* |
| Swarm commands need to get under 100 ms | 59 ms to 11 machines, measured for this plan |

## 1. Executive summary

**Three interface moves**

1. **Repaint what changed, not the screen.** A typed letter changes 0.02% of a 1080p screen, but the whole scene is drawn again: 5.2 to 6.6 ms. Drawing only its line takes 0.14 ms and gives the same screen, pixel for pixel (measured on the host). `Desktop::draw(area)` can already do it; nobody passes it a small area.
2. **Show each token as it arrives.** Nothing wakes the desktop for a token, so the Chat window repaints 4 times a second, about 9 tokens at a time. A few lines fix it, and it is the change people will notice most.
3. **One small toolkit for sandboxed apps.** WebAssembly apps have no windows today. Two new host calls and a list of cards give them one, without giving them pixels.

**Three kernel and engine moves**

4. **Break the 10 ms floor.** Keys, frames and team commands all wait for the same 10 ms tick. A 1 ms tick on core 0, only while someone waits, shortens all three.
5. **Conversation memory in blocks.** One conversation reserves 24 KB per token, 50 MB for 2,048 tokens. 32 agents would reserve 1.6 GB and mostly not use it. This, not speed, is what stops more agents.
6. **Lift the 8-agent limit.** The same engine on Linux gives 122–127 tokens/s with 32 agents, against 109–118 with 8 (measured). The limit is a constant.

**The bet: the screen is the scheduler.** On the Agent Deck, the size of an agent's card *is* its share of the model. Make a card larger and the engine gives that agent more tokens, enforced, and measured on the card itself. Section 2.4 has the arithmetic, and section 4 the benchmark that has to prove it.

## 2. Interface blueprint

### 2.1 Where the time goes today

| Measured | 1280×800 | 1920×1080 | 3840×2160 |
|---|---|---|---|
| Host: a letter, whole scene drawn (today) | 3.8–4.3 ms | 5.2–6.6 ms | 14.2–16.7 ms |
| Host: a letter, only its window | 1.3–1.4 ms | 1.5–1.7 ms | 1.9–2.3 ms |
| Host: a letter, only its line | 0.15 ms | 0.14 ms | 0.20 ms |
| Host: clock and system core update | 2.1–2.4 ms | 2.6–2.8 ms | 4.5–6.7 ms |
| Host: pointer moves | 0.01 ms | 0.02 ms | 0.04 ms |
| Virtual machine: key seen to drawn, median of 55 | 6.5–16.3 ms | 7.8–12.8 ms | not measured |
| Virtual machine: the same, slowest | 25–26 ms | 23–38 ms | not measured |

Host numbers are medians of 60 frames, from two runs. After each partial redraw the whole scene was drawn again to compare: 0 pixels differed. The virtual machine's ranges are three runs each at 1080p and 1280×800. The virtual machine's firmware falls back to 1280×800 when asked for 4K, so 4K is only measured on the host.

The kernel looks for keys once per tick, so **0 to 10 ms come before** the virtual machine's numbers. A key at 1080p therefore takes about 13 to 18 ms, and up to about 48 ms. After each frame the desktop also rests at least 2 ticks (`FRAME` in `kernel/src/desktop.rs`), which holds animation to roughly 35 frames a second (*estimate*). The 16 ms goal is met on a good key and missed on a bad one.

### 2.2 Design system

**Direction: a dark instrument.** The ground is nearly black and flat. Colour means that something is computing, or that you can act on it. No decoration glows. An idle machine is quiet, and a busy one lights up exactly where the work is.

*Why this and not more glass and neon:* glow everywhere says nothing, and shadows and halos are the most expensive pixels in a software renderer. *Why not a light theme first:* two themes double the checking. High contrast (2.6) comes first, since some people need it.

This goes into a new `ui/src/theme.rs`, in place of `pub mod theme` in `ui/src/desktop.rs`:

```rust
use crate::canvas::{Color, Font};

// Surfaces, from back to front.          OKLCH (L C H)     contrast on PLATE
pub const GROUND: Color = 0x0B0D12;    // 0.159 0.011 268
pub const WELL: Color = 0x07090D;      // 0.139 0.010 262   text fields, terminal
pub const PLATE: Color = 0x12151C;     // 0.196 0.015 267   cards and windows
pub const RAISED: Color = 0x1A1E27;    // 0.235 0.018 266   title bars, menus
pub const EDGE: Color = 0x2A303D;      // 0.309 0.025 266   dividers, never the only sign
pub const CONTROL: Color = 0x667085;   // 0.544 0.035 265    3.7  outline of a control
// Text.
pub const INK: Color = 0xE9ECF2;       // 0.943 0.009 265   15.4
pub const INK_2: Color = 0xA6ADBD;     // 0.747 0.024 267    8.1
pub const INK_3: Color = 0x8A92A4;     // 0.659 0.028 266    5.9
// Meaning.
pub const IRON: Color = 0xF47B3C;      // 0.712 0.167  46    6.7  you can act here; heat
pub const ON_IRON: Color = 0x2A0F04;   //                    6.6  on IRON
pub const MIND: Color = 0x3FE0F0;      // 0.833 0.129 205   11.4  a model is at work
pub const GOOD: Color = 0x3CC8B4;      // 0.754 0.121 181    8.8
pub const WARN: Color = 0xF2B84B;      // 0.817 0.140  80   10.2  80% of a budget
pub const BAD: Color = 0xFF6B5E;       // 0.709 0.183  28    6.5

// Type: the seven fonts in `ui/assets`, by role. Size / line in pixels.
pub const FIGURE: Font = Font::Huge;   // 42/48  one number per screen
pub const TITLE: Font = Font::Large;   // 21/26
pub const LABEL: Font = Font::Bold;    // 14/16
pub const BODY: Font = Font::Regular;  // 14/16, set on 20
pub const NOTE: Font = Font::Small;    // 12/14, never for errors
pub const CODE: Font = Font::Mono;     // 15/18

// Space: steps of 4. Nothing in between.
pub const S1: i32 = 4;
pub const S2: i32 = 8;                 // inside a control
pub const S3: i32 = 12;                // between controls
pub const S4: i32 = 16;                // inside a card
pub const S6: i32 = 24;                // between cards
pub const TARGET: i32 = 32;            // least height of anything clickable

// Corners.
pub const R_CONTROL: i32 = 6;
pub const R_CARD: i32 = 10;
pub const R_WINDOW: i32 = 12;

// Elevation: (shadow size, strength). Cards lie flat; only what floats has a shadow.
pub const FLAT: (i32, i32) = (0, 0);
pub const FLOAT: (i32, i32) = (18, 120);   // menus, notices
pub const FRONT: (i32, i32) = (26, 170);   // the window in front

// Motion, in milliseconds. All of it eases out: 1 - (1 - t)^3, from a table of 16.
pub const QUICK: u32 = 80;             // hover, press
pub const MOVE: u32 = 160;             // cards change place or size
pub const ENTER: u32 = 240;            // a window or notice appears
pub const COOL: u32 = 400;             // a new token fades from IRON to INK
```

`IRON` keeps the value that `test.py` checks today. All text colours reach at least 4.5 to 1 on `PLATE` and `RAISED`, and `CONTROL` reaches 3 to 1 (computed). At this size the fonts fit 100% scale only; 200% for 4K screens needs a second set, about 4 times the bytes, so it waits for real 4K hardware.

**Four motifs that make it IronMind**

| Motif | What it looks like | What it means |
|---|---|---|
| **Heat edge** | A 2-pixel line on top of a card, from `EDGE` to `IRON` | The card's part of the tokens or processor time right now |
| **Budget rule** | A thin bar at the bottom: used, peak as a notch, limit at the end | The kernel's own numbers. `WARN` from 80% |
| **Cooling tokens** | New words arrive in `IRON` and cool to `INK` in 400 ms | Where the answer is being written. Costs one or two lines per frame |
| **Hexagon** | The logo's cell | A machine. Used for nothing else |

**Icons:** the 11 that exist, and no new style. **Window chrome:** a 34-pixel title bar on `RAISED`, with name, then a chip for the wall the program runs behind (`kernel`, `ring 3` or `sandboxed`), then the budget rule along the bottom. Only the kernel draws chrome, so an app cannot claim to be something else.

**AI parts:** *agent card* (name, state, last two lines, tokens/s, share), *model chip* (name, size, `MIND` dot while it computes), *token stream* (cooling tokens), *budget meter* (the budget rule with numbers).

### 2.3 Compositor

```
 key, mouse ─► event queue ─► Desktop::event ─┐
 token, job, team news ───► Desktop::wake ────┤  what changed: up to 8 rectangles
 animation clock ─────────────────────────────┘
                                              ▼
      1 merge      join rectangles that touch; over 60% of the screen: one full draw
      2 draw       scene drawn back to front, clipped to each rectangle, in RAM
      3 compare    row by row with what the screen shows (exists today)
      4 copy       only changed runs go to the framebuffer (exists today)
                                              ▼
                                        framebuffer
```

**Rendering rules**

- One thread, integer math, no processor extensions needed: the desktop must not take the shared-work slot from a chat.
- Blur is computed once, for the wallpaper, as now. Nothing that moves is blurred.
- Shadows and halos come from strips prepared at boot, not from per-pixel distance math.
- Full redraws are for opening a window, never for typing, tokens or the pointer.

**Frame budget at 1080p, 60 frames a second (16.6 ms)**

| Step | Budget |
|---|---|
| Events and state | 0.5 ms |
| Merge and layout | 0.5 ms |
| Draw, up to a window's area | 3.0 ms |
| Compare and copy | 2.0 ms |
| **In all** | **6.0 ms**, so 10 ms of each frame stay free for jobs |

*Why damage rectangles and not one buffer per window:* a buffer for each 1080p window costs 8 MB and helps only while dragging, and a window's area already draws in under 2 ms. *Why not a tile grid:* rectangles are what `draw(area)` takes today, so this is a change of about one file.

**Isolation.** The compositor stays a kernel task, since it owns the framebuffer and draws only from kernel state. Untrusted code never gets a pixel buffer, a pointer into the kernel or a view of the screen. Apps send a list of at most 64 KB with 8 kinds of item, and safe Rust checks each length before reading it. No new `unsafe`. Ring-3 programs keep their address spaces, WebAssembly stays the default, and `kill` still stops both.

### 2.4 The bet: the screen is the scheduler

Every system lets you arrange windows. Some speed up the one in front; that idea is [patented](https://image-ppubs.uspto.gov/dirsearch-public/print/downloadPdf/5867160) and widely used. Two searches for this plan found no system where a window's *size* sets its share of the machine. That is not proof that none exists.

On the Agent Deck, a card has one of three sizes: 1, 2 or 4 shares. The engine moves up to 8 agents per pass over the weights. With more than 8, someone has to choose who gets the next pass, and the cards are the choice.

| 32 agents, 120 tokens/s in all (*estimates*) | Even shares | One card at 4 |
|---|---|---|
| That agent | 3.8 tokens/s | 13.7 tokens/s |
| Each of the others | 3.8 tokens/s | 3.4 tokens/s |
| All together | 120 tokens/s | 120 tokens/s |

**Beyond 8 agents this is free**, because every pass stays full. With 8 or fewer it is not: giving one agent 4 times the passes takes it from 12.7 to about 25 tokens/s, while the total falls from 101 to about 69 (*estimate*). The Deck shows that total, so the price is visible.

The rule in the engine: each agent has a counter that grows by 4 ÷ share for every token it gets; a pass takes the 8 lowest counters. It is about 20 lines in `ask_all` (`llm/src/lib.rs`), in place of `waiting.chunks(BATCH)`. Processor budgets (3.2) later apply the same shares to jobs.

*Why steps of 1, 2 and 4 and not free sizes:* a person can predict them, set them from the keyboard, and a benchmark can check them.

### 2.5 Toolkit

**Written like immediate mode, kept like retained mode.** The app describes its whole panel each time. The system compares the new list with the last one, so it knows what changed, repaints only that, and has a tree for screen readers.

- New crate `panel` for apps: `no_std`, no dependencies.
- New file `ui/src/panel.rs`: checks the list, lays it out, draws it with the theme.
- Two calls in `wasm/src/lib.rs`, next to the WASI ones: `ui.show(list, length)` and `ui.wait(buffer, length, milliseconds)`. `wait` blocks the job, so an idle app costs nothing.
- Kinds of item: card, row, text, chip, meter, field, button, stream. No colours, positions or fonts: apps choose a meaning, the theme chooses the look. They get high contrast, right to left and keyboard use without doing anything.
- Limits: 64 KB and 512 items per list, 30 lists a second.

A complete app, 23 lines. It compiles against a stand-in for the crate:

```rust
use panel::{run, Tone};

/// A note counter: a field, a button, a budget meter and a list.
fn main() {
    let mut draft = String::new();
    let mut notes: Vec<String> = Vec::new();
    run("Notes", |ui| {
        ui.card("New note", |c| {
            c.chip("sandboxed", Tone::Mind);
            let entered = c.field("Write something", &mut draft);
            if c.button("Add") || entered {
                notes.push(core::mem::take(&mut draft));
            }
            c.meter("Notes", notes.len() as u64, 100);
        });
        ui.card("All notes", |c| {
            for note in &notes {
                c.text(note);
            }
        });
    });
}
```

*Why not give apps a canvas:* then every app needs its own fonts, contrast, right to left and screen reader support, and most would have none. *Why not HTML:* a browser engine is larger than this whole system.

### 2.6 Three screens

They replace things rather than add to them. The Deck takes over from Monitor and the system core, the Shelf from the model list in Chat, and the Map from the Team list.

**Agent Deck**: who is working, and how the machine is shared.

```
┌ Deck ───────────────────────── 32 agents · 118 tokens/s · 1.1 of 1.7 GB ┐
│ ┌═ heat ═════════════════════════════┐ ┌─────────────┐ ┌─────────────┐ │
│ │ reviewer         ● qwen2.5-0.5b  ×4│ │ tests     ×1│ │ docs      ×1│ │
│ │ The lock is taken twice when the   │ │ 3 of 9 pass │ │ waiting     │ │
│ │ second reader arrives before ▍     │ │ 3.4 tok/s   │ │ 0.0 tok/s   │ │
│ │ 13.7 tok/s                         │ └─ ▓▓░░░ ─────┘ └─ ▓░░░░ ─────┘ │
│ └─ memory ▓▓▓▓▓▓▓░|░░░ 21 of 32 MB ──┘ ┌─────────────┐ ┌─────────────┐ │
└────────────────────────────────────────────────────────────────────────┘
```

Arrows choose a card. `+` and `-` change its share. Enter opens the conversation. Space pauses. Delete stops it, with 5 seconds to undo. Typing starts a new agent.

**Model Shelf**: what can run here. One row per model file: name, size, bits, memory it needs, and whether it fits *now* ("fits, 1.3 GB stay free" or "needs 410 MB more"). Enter loads it, and the row itself fills as it loads. The last measured tokens/s stays on the row.

**Swarm Map**: the team as hexagons. This machine is in the middle. Fill shows load, a `MIND` dot shows a model, and a line lights up while a command travels. Letters choose machines, Enter opens a command line to those chosen, and answers arrive in one column, grouped when they are the same. Up to 64 machines, the team's own limit.

**Input.** Everything works from the keyboard. One focus at a time, always visible: a 2-pixel `IRON` outline, 2 pixels outside the control. Tab goes between cards, arrows inside one, Escape goes back out. The Menu key opens one line that takes an app, a file, a command or a question. No gestures: nobody here has a touch device to test them on.

### 2.7 Latency budgets

| | Today | Budget | How |
|---|---|---|---|
| Key to framebuffer, 1080p, median | about 13–18 ms | **4 ms** | 1 ms tick, small rectangles |
| The same, slowest of 100 | up to about 48 ms | **16 ms** | The same, and no rest before a key |
| Token to framebuffer | up to 250 ms | **20 ms** | Wake the desktop on a token |
| Animation frame | about 28 ms (*estimate*) | **16.6 ms** | Rest measured in ms, not ticks |
| Window open, first content | not measured | **50 ms** | One full draw, then small ones |
| Start a sandboxed app, run it and end | 17.7 ms (16.0–18.7) | **10 ms** | 1 ms tick |
| Load the 0.5B model | 0.36 s | **0.30 s** | Clear freed memory while idle |
| Command to 11 machines | 59 ms | **20 ms** | 1 ms tick while a call is open |

A screen adds up to 16.7 ms of its own at 60 Hz. No software can remove that, and these numbers do not include it.

### 2.8 Accessibility and languages

- **Screen reader.** The list that draws a panel is also its tree: role, label, value, state. First step: a `read` command and a serial line that say what has the focus, which a braille display or another computer can use. Speech needs a synthesizer that does not exist here yet, so do not claim it.
- **High contrast.** White on black at 21 to 1, `IRON` as `FFB38A` (12.1), `MIND` as `7FF4FF` (16.3), every `EDGE` white. The same names with other values, chosen at run time.
- **Never colour alone.** Every state also has a word or a mark.
- **Reduced motion.** `MOVE`, `ENTER` and `COOL` become 0. Meters still change.
- **Right to left.** Arabic exists for the terminal and menus (`ui/src/arabic.rs`). The panel layout mirrors rows itself, so apps need no code. Numbers, code and meters of time stay left to right.
- **Translation.** `arabic::tr` looks text up in one table. Move it to one file per language when a second language arrives, not before.

### 2.9 Building the interface

| Step | Size | Files | Go on when |
|---|---|---|---|
| **U0 Measure** | S | `ui/examples/frames.rs`, a `frames` shell command, `tools/keys.py` | Two runs agree within 15% |
| **U1 Skeleton: small rectangles, tokens at once** | S | `ui/src/desktop.rs`, `kernel/src/desktop.rs`, `kernel/src/chat.rs` | A letter draws in ≤ 0.5 ms on the host. A test draws every step both ways, whole and partial, and compares all pixels |
| **U2 Design system** | M | new `ui/src/theme.rs`, all of `ui/src/*.rs` | No colour written outside `theme.rs`; a test checks contrast; high contrast works |
| **U3 Compositor: animation clock, prepared shadows** | M | `ui/src/canvas.rs`, new `ui/src/motion.rs`, `kernel/src/interrupts.rs` | 60 frames a second at 1080p in QEMU while a chat keeps 95% of its speed. If not, stay at 30 |
| **U4 Toolkit** | L | new `panel/`, `ui/src/panel.rs`, `wasm/src/lib.rs`, `kernel/src/apps.rs` | The example runs; 10 million broken lists do no harm; a flooding app costs the desktop under 10% |
| **U5 Screens** | L | new `ui/src/deck.rs`, `shelf.rs`, `map.rs`; Monitor removed | Every action works without a mouse; the Deck benchmark passes |
| **U6 Polish** | M | screenshots, sounds off by default, Arabic review | All 62 system checks and all unit tests pass |

## 3. Optimization roadmap

### 3.1 The shared finding: one tick, three delays

The kernel polls the keyboard and network, and wakes sleepers, every 10 ms. A command to one machine takes 27 to 59 ms and to eleven 58 to 61 ms, nearly the same, so the machines do work at once. The times gather near 29, 39 and 59 ms: whole ticks, not work. `call` and the team task both sleep a full tick between looks (`sched::sleep(1)` in `kernel/src/team.rs`).

**Change:** core 0 ticks every 1 ms while a call is open or an input device was used in the last 2 seconds, and every 10 ms otherwise. `TICKS` still counts 10 ms, so nothing that measures time changes. *Why not device interrupts at once:* they are the better end state, but need MSI-X in two drivers and only pay fully on real hardware. *Why not 1 ms always:* a node would wake 1,000 times a second to do nothing.

### 3.2 Findings by council seat

File names without a folder are in `kernel/src`.

| Seat | Bottleneck | Change | Files | Expected | Check |
|---|---|---|---|---|---|
| **Kernel** | 10 ms tick | 1 ms on core 0 while someone waits | `interrupts.rs`, `desktop.rs`, `team.rs`, `sched.rs` | Key 13–18 → 4 ms with U1, command 59 → 20 ms (*estimates*) | `tools/keys.py`, `tools/swarm.py` |
| **Kernel** | Memory is cleared when a job starts: 77 ms of 0.39 s | Clear freed memory while idle; a block counts as clean only when all of it was written | `memory.rs`, `smp.rs`, `windows.rs` | Load 0.36 → 0.29–0.30 s (*estimate*) | `tools/race.py` |
| **Kernel** | A job needs one unbroken block; the largest block is used first | Take the smallest that fits | `memory.rs` | More large jobs start; no change on an empty machine | 8 small jobs, then the largest that `mem` showed |
| **Kernel** | Prefetching weights with idle cores | **Do not build.** An answer already reads at 13 of 15–17 GB/s | – | 0 | – |
| **Kernel** | A path around the 1/64 heap share | **Do not build.** Models are not in the heap | – | 0 | – |
| **Scheduler** | Spin or park by number of agents | **Do not build.** Hand-over costs 0.5% of a token | – | ≤ 0.5% | – |
| **Scheduler** | A chat beside back-to-back training | Nothing now: it keeps 98% (42.3 → 41.5) | – | – | `tools/mixed.py` |
| **Scheduler** | No processor budgets; helpers' time is charged to nobody | Charge it, then `--cpu 25%` | `sched.rs`, `smp.rs`, `shell.rs` | Within 5 points of the share | `run spin --cpu 25%`, then `ps` |
| **Engine** | At most 8 agents | Queue with shares (2.4) | `llm/src/lib.rs`, `programs/src/chat.rs`, `kernel/src/chat.rs` | 32 agents at ≥ 115 tokens/s (*estimate*; 122–127 on Linux) | `agents 32` |
| **Engine** | A conversation reserves all its memory: 24 KB per token | Blocks of 256 tokens (6 MB), taken when needed | `llm/src/model.rs` | 32 agents of 300 tokens: 1.6 GB → 0.4 GB (*estimate*) | Checksums equal; peak in `ps` |
| **Engine** | 4 guessed tokens; the kernels take 8 vectors | Up to 7 | `llm/src/lib.rs` | Up to 1.5× when an answer repeats text, 0% otherwise (*estimate*) | `tools/race.py` with an edit question |
| **Engine** | AVX-512 | **Wait for hardware.** Memory is the limit | – | – | – |
| **Swarm** | Splitting weights over machines | **Do not build** for models that fit in one: slower by one network trip per machine and token | – | negative | – |
| **Swarm** | Guessing tokens on another machine | **Do not build.** A guess is worth at most a 25 ms token and arrives after a network trip | – | about 0 | – |
| **Swarm** | Agents stay on one machine | Send whole agents to machines with a model | `team.rs`, `session.rs` | 2 PCs: about 1.9× (*estimate*) | Two real PCs |
| **Swarm** | 4 requests at once per machine, run in turn | Leave until measured under load | `team.rs` | – | `tools/swarm.py` with 4 callers |

**Safety of the kernel changes.** None needs new `unsafe` beyond clearing memory, which already exists. For idle clearing the argument is: a block is either *clean*, *dirty* or *being cleared*; only the pool's lock changes that; `open_arena` hands out clean blocks as they are and clears the others itself. Test: a job fills its memory and ends, and the next job reads only zeros, 1,000 times, with helpers busy.

### 3.3 Priority matrix

Score = impact × confidence ÷ risk, each from 1 to 5.

| | Change | Impact | Confidence | Risk | Score |
|---|---|---|---|---|---|
| 1 | Measurement tools (U0) | 4 | 5 | 1 | **20** |
| 2 | Tokens shown at once (U1) | 4 | 5 | 1 | **20** |
| 3 | Small rectangles (U1) | 4 | 5 | 2 | **10** |
| 4 | Smallest block that fits | 2 | 5 | 1 | **10** |
| 5 | 1 ms tick while someone waits | 5 | 4 | 2 | **10** |
| 6 | Conversation memory in blocks | 5 | 4 | 2 | **10** |
| 7 | More than 8 agents, with shares | 5 | 4 | 2 | **10** |
| 8 | `theme.rs` and high contrast (U2) | 4 | 5 | 2 | **10** |
| 9 | Clear memory while idle | 3 | 4 | 2 | **6** |
| 10 | Guess up to 7 tokens | 2 | 3 | 1 | **6** |
| 11 | Processor budgets | 3 | 4 | 2 | **6** |
| 12 | Agent Deck (U5) | 5 | 3 | 3 | **5** |
| 13 | Toolkit (U4) | 4 | 4 | 4 | **4** |
| 14 | Agents over several machines | 4 | 3 | 3 | **4** |

### 3.4 Phases

| Phase | Enter when | Work | Leave when |
|---|---|---|---|
| **0 Measure** | Now | U0; `tools/swarm.py`; `agents 32` on Linux in `tools/agents.py`; scenario B of the council report (memory taken without end) | Every number in 2.7 and 3.5 has a command that prints it, or says "not measured" |
| **1 One chat, and the feel of it** | Phase 0 done | U1, 1 ms tick, smallest block, idle clearing, U2 | Key ≤ 4 ms median and ≤ 16 ms at worst; load ≤ 0.30 s; chat no slower than before |
| **2 Many agents** | Phase 1 done | Memory in blocks, queue with shares, 7 guesses, U3 | 32 agents ≥ 115 tokens/s in a 2 GB machine; 8 agents ≥ 100; same checksums |
| **3 Swarm** | Two real PCs at hand | Agents over machines; device interrupts for the network; Swarm Map | 2 PCs ≥ 1.8× one; 11 machines ≤ 20 ms |
| **4 Mixed work** | Phase 2 done | Processor budgets, U4, Agent Deck, U6 | Chat keeps ≥ 90% beside 4 busy programs, 8 agents and an app; the Deck benchmark passes |

Phases 3 and 4 do not need each other. If no second PC is at hand, go to 4.

**The last 9% of single chat has no known cause.** Disk writing, context size, hand-over cost, core 0, the desktop, virtual devices and page size are ruled out. Phase 1 gives it one attempt: count cycles and memory reads per layer on both systems, and compare. If that shows no difference to fix, stop, and call it a loss to Linux of 9%.

### 3.5 Scale targets

Tokens per second in all, one laptop, 8 cores.

| Agents | IronMind now | Target | Linux, one batched process | Linux, a process each |
|---|---|---|---|---|
| 1 chat, alone | 36.7 | 38 | 40.4 | 40.4 |
| 8 | 101.5 (94–110) | 105 | 97.0; 109–118 today outside Docker | 43.0 |
| 32 | not possible | 115 | 122–127 | not measured |
| 56 | not possible | 115, if memory allows | not measured | not measured |

| Machines | IronMind now | Target | Linux |
|---|---|---|---|
| 1: command to another | 27–59 ms | 10 ms | not measured |
| 12 on one laptop: command to all | 59 ms | 20 ms | not measured (`ssh` to 11, in Phase 0) |
| 2 real PCs: agents | not possible | 1.8× one PC | not measured |
| 12 or more real PCs | not measured | set after 2 PCs work | not measured |

## 4. Scorecard

| Scenario | Baseline | Target | How it wins | Proof |
|---|---|---|---|---|
| **Edge device** | A node boots with 96 MB; app start to end 17.7 ms. Linux not measured | 8 agents and one sandboxed app for 60 s in 2 GB, agents keep 80% | One system image, budgets, conversation memory in blocks | Scenario C of the council report |
| **AI workstation** | Chat 36.7 against 40.4: **Linux leads**. Load 0.36 s against 0.52 s from disk | Chat 38, load 0.30 s, key ≤ 4 ms | Warm memory, small repaints. Do not claim chat | `tools/race.py`, `tools/keys.py` |
| **AI server** | 8 agents: 101.5 against 97.0 batched and 43.0 as processes | 32 agents: 115 in 2 GB | Sharing one model is the default here; on Linux you have to build it | `agents 32`, `tools/agents.py` |
| **Swarm** | Command to 11 machines: 59 ms | 20 ms; agents 1.8× on 2 PCs | Every machine already has the key, the shell and the engine | `./swarm.sh 12`, `tools/swarm.py` |
| **Mixed work** | Chat keeps 95% beside 4 busy programs; Linux 49%, or 91% with `nice` | 90% beside 4 programs, 8 agents and an app | Order fixed in the kernel, not left to settings | `tools/mixed.py` |

**The one thing no other system was found to do:** an agent's size on screen is its share of the model. The proof is a new `tools/deck.py`:

1. Start 32 agents with even shares. Record tokens/s of each for 20 seconds.
2. Press `+` twice on one card, so it has 4 shares. Record again.
3. **Pass:** that agent gets at least 3 times what it had, within 1 second of the key; all agents together lose at most 5%; every answer has the same checksum as before.

If it does not pass, the Deck is a nice monitor and nothing more, and this plan's main claim is dropped.

## 5. Risks

| What could go wrong | What shows it | Way back |
|---|---|---|
| A small repaint leaves old pixels | The test that compares partial and whole drawing after each step | Draw the window's whole area: still under 2 ms |
| A 1 ms tick slows answers | `tools/race.py`: more than 1% slower | Only on for open calls, not for input |
| Repainting per token slows the chat | The same | At most 30 repaints a second |
| Memory in blocks changes answers | Checksums in `tools/agents.py` | One block as large as the context: today's layout |
| Shares starve an agent | `tools/deck.py`: an agent without a token for 5 s | Counters may differ by at most 64 tokens |
| An app attacks the system through its list | Random lists, 10 million, in `cargo test`; apps like `bomb.wasm` in `test.py` | Switch the two calls off; apps keep text output |
| An app floods the desktop | Frame time beside a flooding app | 30 lists a second, then `show` waits |
| Uncleared memory reaches another program | The check in `hello-rust`, run by `test.py` | Clear at start again |
| A comparison flatters IronMind | Turns alternate, `docker ps` is empty, fresh model per question | Throw the run away |

The last risk was real here too. While measuring for this plan, one "4K" run turned out to be 1280×800, one container used an old start script, and one set of "program starts" timed error messages. All three were found by looking at raw output, and thrown out.

## 6. Dissent

**Should screen size control the scheduler?**
*For (Strategist, Input):* it is the only idea here that is new, it makes an invisible thing visible, and beyond 8 agents it costs nothing.
*Against (Scheduler, Accessibility):* people resize windows to read them, not to assign processor time. Someone who cannot see sizes gets nothing from it.
*Call:* only on the Deck, never for ordinary windows. Three fixed sizes, shown as ×1, ×2, ×4, set with `+` and `-`, read aloud as a number.

**Compositor in the kernel, or in ring 3?**
*For ring 3 (Security):* a drawing bug could not stop the system.
*For the kernel (Compositor):* it already works, and a move adds two switches and shared memory to each frame.
*Call:* stay in the kernel, but keep parsing of app lists in the `ui` crate, in safe Rust, so that it can be tested on a host and moved later. Look again before the first release for others to use.

**A 1 ms tick, or device interrupts?**
*For interrupts (Kernel):* no waking for nothing, and lower delay still.
*For the tick (Planner):* one place to change, and three delays shorter this week.
*Call:* the tick now. Interrupts in Phase 3, where real network cards make them pay.

**Restraint, or spectacle?**
*For spectacle (Strategist):* people share screenshots, and quiet ones do not travel.
*For restraint (Visual identity):* when 32 agents run, the light *is* the spectacle, and it is true.
*Call:* restraint. The Deck with 32 agents is the screenshot.

**Half-precision conversation memory?**
*For (Engine):* halves it at once.
*Against (Verification):* it changes answers slightly, and then equal checksums no longer prove anything.
*Call:* blocks first, since they save more here. Half precision only if 56 agents still do not fit.

**Chase the last 9% of single chat?**
*For (Strategist):* it is the first number anyone compares.
*Against (Engine):* seven causes are ruled out, and both systems wait for the same memory.
*Call:* one comparison, layer by layer, then stop.

## Start here

1. Turn the timing code used for this plan into `ui/examples/frames.rs` and `tools/keys.py`.
2. In `kernel/src/desktop.rs`, let `due()` also ask whether the chat has new text. Watch an answer in the Chat window.
3. In `ui/src/desktop.rs`, replace `dirty: bool` with a list of rectangles. Begin with the terminal and Chat; everything else still marks the whole screen.
4. Write the test that compares partial and whole drawing before step 3, and see it fail when a rectangle is made too small on purpose.
