# Security and AI benchmarks

[← Back to IronMind](../README.md)

26 December 2026, IronMind 0.6. One reviewer (Claude) in nine seats, working from the source, from attacks on running machines and from measurements on one laptop: Intel i7-9750H, 6 cores and 12 threads, 8 of them for each virtual machine, QEMU with KVM in Docker in WSL2. Every protection was on in every measurement.

**How to read it**

- Numbers are medians, with a 95% confidence interval in brackets, and *n* runs. Runs on this laptop vary by 10 to 20%. It slows itself down when hot, from 3.6 to 2.9 GHz within 20 seconds of full load, so comparisons change their order each round and pause in between.
- A check on all cores runs before and after each timed run of the comparisons with Linux. A run that something else disturbed is repeated, up to 3 times, and then kept. In the final runs none needed it.
- **Proven** is not used here for tests. A test shows that an attack failed, not that every attack does. Nothing in IronMind is formally proven yet.
- **Unproven** marks a claim without a test, a log or an argument, or a comparison that was not measured.
- Linux means Ubuntu in WSL2 on the same laptop unless a row says otherwise. Windows was not measured anywhere: see [the benchmarks](benchmarks.md#side-by-side).

Run any of it yourself, in WSL after `./build.sh`: `./iron bench security`, and likewise `aisec`, `swarm`, `desk`, `start`, `soak`, `crypto`, `ai`, `unsafe`.

## 1. Executive summary

**Security benchmarks that IronMind wins today**

- **Starting an isolated program takes 2.1 [1.6, 2.6] ms.** With `bubblewrap` on Linux it takes 6.2 [5.7, 6.6] ms and with a Docker container 565 ms. A Linux process that is not cut off at all takes only 0.7 [0.7, 0.7] ms, so isolation has its price here as well.
- **An attacking program ends alone, and quickly.** 30 kinds of attack from user mode, 30 runs each: all contained, with the prompt back after 1.5 to 6.6 ms for all but one. No comparable published numbers were found, so this is a first number and not a victory over a rival's.
- **Every `unsafe` block has its reason written beside it:** 240 of 240, and the check fails if one is missing. For scale, that is one block per 204 lines of Rust.

**AI benchmarks that IronMind wins today**

- **A chat beside 4 busy programs keeps 98% of its speed.** On Linux it keeps 51% as systems come, and 92% if an administrator sets `nice` for the other programs. In tokens/s that is 41.3 against 23.0 and 41.5, so with `nice` Linux is as fast.
- **8 agents on one model write 122.2 tokens/s.** As 8 separate programs on Linux: 41.7. If one Linux program batches them as IronMind does: 118.1, which is within the noise. **With 32 agents, batched Linux is ahead**, 142.0 against 135.3.

**Gaps to close first**

- **One chat is still a little slower than on Linux**, 38.8 against 41.1 tokens/s in the same virtual machine.
- **Matrix products are 9% slower than on Linux**, 359 against 396 GFLOPS, medians of 15 with the same Rust code. An earlier comparison had IronMind 16% ahead, with 6 runs. Single runs go from 207 to 410, so 6 were too few.
- **Starting a program takes three times as long as a plain Linux process**, 2.1 [1.6, 2.6] against 0.7 [0.7, 0.7] ms.
- **Nothing is formally proven, and nobody else has reviewed the security.** The cryptography is written here and unaudited.
- **Everything ran in virtual machines on one laptop.** Real PCs, two PCs, GPUs, 7B models and days of running are all unmeasured.

**The category nobody else publishes: the speed of a language model while its own computer is under attack.** Two searches found benchmarks for escapes from sandboxes and studies of one tenant slowing another, but none that gives tokens per second beside hostile programs together with the time to contain them. IronMind's first numbers: 41.9 [41.0, 42.2] tokens/s alone, 40.7 [39.7, 41.2] beside 4 endless programs, and 32.8 [31.6, 33.5] beside 4 that flood the memory. The last was 5.5 until this report found it; section 6 has the fix.

Related work that measures one side of it: [memory attacks between tenants](https://arxiv.org/pdf/2611.16189), [fairness of answer times between tenants](https://arxiv.org/pdf/2609.18112), [escapes from agents' sandboxes](https://arxiv.org/html/2603.02277) and [what sandboxes for AI code cost](https://arxiv.org/html/2606.08433). None of their numbers can be put beside these: the machines, models and attacks differ.

## 2. Benchmark suite

Baselines are Linux as it comes, on the same laptop. "—" means not measured. A target that is already met stays as a limit that must not be broken.

### Table A: security

| ID | Scenario | Metric | Baseline | IronMind now | Target | Command | Mechanism |
|---|---|---|---|---|---|---|---|
| A1 | Read, write or run the kernel's memory from ring 3 | contained, ms until the prompt | — | 90/90, 1.6 to 2.2 ms | 30/30, under 10 ms | `./iron bench security` | Own page tables, SMEP, SMAP |
| A2 | Change its own code, run its data or stack | contained, ms | — | 90/90, 1.6 to 2.0 ms | 30/30, under 10 ms | same | No page is writable and runnable |
| A3 | Privileged instructions: `cli`, `hlt`, ports, MSRs, page tables | contained, ms | — | 180/180, 1.6 to 1.9 ms | 30/30, under 10 ms | same | Ring 3 |
| A4 | Fake the timer or a task switch, raise its rights | contained, ms | — | 120/120, 1.6 to 1.9 ms | 30/30, under 10 ms | same | One gate is open to ring 3 |
| A5 | Make the kernel read or write a forbidden address | contained, ms | — | 150/150, 1.5 to 4.0 ms | 30/30, under 10 ms | same | Every address checked against the job |
| A6 | Overflow the stack | contained, ms | — | 60/60, 1.6 to 2.1 ms | 30/30, under 10 ms | same | The memory below the stack is not the program's |
| A7 | Random calls to the kernel | programs that ended alone | — | 30 of 30 | all | same | Checked numbers and arguments |
| A8 | 81 + 93 Windows functions with made-up arguments, 4,000 calls each | programs that ended alone | — | 300 of 300 | all | same | Checked accessors only |
| A9 | Go over the memory budget | contained, ms | OOM killer picks a process | 30/30, 4.2 ms | 30/30, under 10 ms | same | An arena per job |
| A10 | Use up the kernel's own memory: many blocks, endless text | contained, ms | — | 90/90, 2.7 to 64.6 ms | 30/30, under 100 ms | same | A bound for each call |
| A11 | Files without end | refused after | disk or inode quota | 50,996 held or 1,122 direct files, the kernel goes on | refused | same | The file system knows what memory is left |
| A12 | Read what an earlier job left in memory | contained, ms | pages come cleared | 30/30, 6.6 ms | 30/30 | same | Memory is cleared between jobs |
| A13 | WebAssembly: memory bomb, endless recursion | contained, ms | — | 60/60, 1.5 to 1.6 ms | 30/30, under 10 ms | same | Caps of the interpreter |
| A14 | WebAssembly: leave its folder, use calls it has no right to | tests | — | all refused | all refused | `cargo test -p wasm`, `python3 test.py rights` | Rights per folder, asked for |
| A15 | Stop an endless program | ms, seen from outside | — | 4.8 [4.5, 5.2] | under 20 ms | `./iron bench security` | `kill` on another core |
| A16 | Stop it inside a kernel call with every core busy | ms | — | 15.4 [14.0, 17.8] | under 50 ms | same | The kill waits for the call, not for the program |
| A17 | A precise clock for listening to the cache | smallest step | 1 cycle | 4,096 cycles | 4,096 or more | same, `clock` | `rdtsc` traps |
| A18 | Does the time of the cryptography depend on secrets? | largest \|t\|, 4.5 is a leak | — | 2.5 | under 4.5 | `examples/timing` | No branch or index on secrets |
| A19 | Damaged input to every parser | crashes in 10 minutes per target | — | none | none in 24 hours | `examples/fuzz` | Safe Rust, lengths checked |
| A20 | Start and end an isolated program | ms | 6.2 [5.7, 6.6] bubblewrap, 565 Docker | 2.1 [1.6, 2.6] | under 5 ms | `./iron bench start` | One arena, few page tables |
| A21 | ChaCha20-Poly1305, one core | MB/s | 2,465 OpenSSL | 1,021 | within 10% | `./iron bench crypto` | AVX2, Rust |
| A22 | Ed25519, signatures checked, one core | per second | 9,988 OpenSSL | 5,678 | half of OpenSSL | same | Safe Rust |
| A23 | X25519, agreements, one core | per second | 34,108 OpenSSL | 20,933 | half of OpenSSL | same | Safe Rust, constant time |
| A24 | Forged, repeated and random traffic beside a team | false members, ms per command | — | 0, 21.6 [20.7, 22.0] ms | 0 | `./iron bench swarm` | Signed greetings, fresh keys |
| A25 | `unsafe` blocks without a written reason | count | — | 0 of 240 | 0 | `./iron bench unsafe` | The command fails if one lacks its reason |
| A26 | Hours of random attacks | halts, KB of kernel memory lost | — | 30 minutes, 16,540 programs, no halt, 73 KB | none in 72 hours | `./iron bench soak` | All of the above |

### Table B: AI

The model is Qwen2.5-Coder 0.5B, the engine is the same Rust code on both sides, and answers are compared byte for byte.

| ID | Scenario | Metric | Baseline | IronMind now | Target | Command | Mechanism |
|---|---|---|---|---|---|---|---|
| B1 | One chat | tokens/s | 41.1 same VM, 37.7 WSL2 | 38.8 | 10% behind at most, then level | `tools/race.py` | 1 GB pages, helper cores |
| B2 | First word | s | 0.09 | 0.10 | 0.10 | same | Prompt in batches |
| B3 | Load the model from disk | s | 0.97 disk, 0.30 already in memory | 0.33 | 0.40 at most | same | NVMe straight into place |
| B4 | One chat beside 4 busy programs | % of its speed kept | 51, 92 with `nice` | 98 | 90 | `tools/mixed.py` | A chat goes before other jobs |
| B5 | 1 agent | tokens/s | 28.1 | 24.9 | level | `tools/agents.py` | |
| B6 | 8 agents | tokens/s | 41.7 apart, 118.1 batched | 122.2 | 100 | same | One pass for 8 agents |
| B7 | 32 agents | tokens/s | 142.0 batched | 135.3 | 115 | same | Seats taken in turns, by share |
| B8 | 56 agents | tokens/s | — | — | 115 | — | Not built: 32 is the most |
| B9 | Same answers as Linux | bytes that differ | 0 | 0 | 0 | same | Integer kernels |
| B10 | A larger share gives more of the model | order of tokens written | — | as the shares say | same | `python3 test.py chat` | Shares per agent |
| B11 | f32 matrix product | GFLOPS | 396 | 359 | 400 | `tools/suite.py` | 6 × 16 AVX2 kernel |
| B12 | int8 weights streamed | GB/s | 13.9 | 13.8 | level | same | AVX2 |
| B13 | bf16 matrix product | GFLOPS | — | — | — | — | Not built. This processor has no bf16 |
| B14 | Memory read | GB/s | 15.6 | 15.4 | level | same | 2 MB pages |
| B15 | Training a small network | ms | — | works, not compared | 10% of Linux | `run train` | Parallel over all cores |
| B16 | One model across machines | tokens/s | — | — | 1.8 × with 2 PCs | — | Not built, needs a second PC |
| B17 | A command on another machine, 2 machines | ms | — | 20.3 [17.8, 20.7] | 50 | `./iron bench swarm` | One connection, kept keys |
| B18 | A command on 12 machines | ms | — | 31.6 [29.9, 32.3] | 100 | same | All at once |
| B19 | A dead machine is noticed | s | — | 3.9 | 4 | same | Greetings each second |
| B20 | Key press until it shows, at 1080p | ms, p99 | — | 0.3, 3.1 | 16 | `./iron bench desk` | Only what changed is drawn |
| B21 | The same beside 16 endless jobs | ms, p99 | — | 0.3, 7.2 | 16 | same | The desktop goes first |
| B22 | Container start to prompt | s | — | 3.3 | 4 | same | |
| B23 | Memory of the idle kernel, 1080p | MB | — | 19.0 | 24 | same | |
| B24 | Size of the system | MB, desktop and node | — | 5.4 and 3.8 | 6 and 4 | `./build.sh` | One file |

### Table C: AI under attack

| ID | Scenario | Metric | Baseline | IronMind now | Target | Command | Mechanism |
|---|---|---|---|---|---|---|---|
| C1 | One chat, nothing beside it | tokens/s | | 41.9 [41.0, 42.2] | | `./iron bench aisec` | |
| C2 | Beside 4 endless attackers | tokens/s | — | 40.7 [39.7, 41.2] | 85% of C1 | same | Scheduler |
| C3 | Beside 4 programs that flood the memory | tokens/s | — | 32.8 [31.6, 33.5] | 60% of C1 | same | Jobs that slow the model are held back |
| C4 | The same, each started with `--cpu 5%` | tokens/s | — | 39.3 [39.0, 39.5] | 85% of C1 | same | Processor budgets |
| C5 | Damaged model files, 8 kinds | refused with a reason | — | 8 of 8 | all | same | Checksums, bounds |
| C6 | A model that is not the pinned one | refused | — | refused | refused | `python3 test.py chat` | SHA-256 while loading |
| C7 | Commands hidden in a question and an answer | commands run | — | 0 | 0 | `./iron bench aisec` | What a model says is text |
| C8 | Another program after the model reads what it left | bytes | — | 0 | 0 | `python3 test.py chat` | Memory cleared, arenas |
| C9 | A program pretends to be the chat | contained, ms | — | 30/30, 1.5 ms | 30/30 | `./iron bench security` | The call checks the job |
| C10 | A sandboxed app, start to end | ms | 6.2 [5.7, 6.6] bubblewrap | 3.3 [3.2, 3.5] | 5 | `./iron bench start` | |
| C11 | What holding a program's changes costs | ms, held and direct | — | 11.5 [11.1, 11.8] and 12.0 [11.8, 12.5] | 10% | `./iron bench aisec` | A second file table |
| C12 | An agent's repair of a test waits for a yes | files changed before it | — | 0 | 0 | `python3 test.py fix` | Held changes |
| C13 | Team command beside forged traffic | ms | — | 21.6 [20.7, 22.0] ms | 50 | `./iron bench swarm` | Cheap refusal |
| C14 | Random bytes as a model file | crashes | — | 0 | 0 | `examples/fuzz` | |

## 3. Scorecard

W, L and T are measured wins, losses and ties against Linux on this laptop. A dash means there is nothing to compare yet, and that is no win.

| Scenario | Result | Why | Proof |
|---|---|---|---|
| **Edge device**, 96 MB node | — | A node boots without a disk in 96 MB and is 3.8 MB large. Only x86-64 PCs, no ARM, no low-power figures | `test.py team`; the comparison is **unproven** |
| **AI workstation**, one person | **L** alone, **W** with other work | 38.8 against 41.1 tokens/s alone. Beside 4 busy programs 98% kept against 51%. Linux has PyTorch, CUDA and every tool; IronMind does not | `race.py`, `mixed.py` |
| **AI server**, many agents | **W** against a process each, **T** against batching | 122.2 against 41.7 and 118.1 tokens/s. With 32 agents batched Linux wins, 142.0 against 135.3. No GPU, so any GPU server wins on speed | `agents.py` |
| **Swarm** of small machines | — | 31.6 [29.9, 32.3] ms for a command on 11 others. One laptop held all of them, and Linux was not measured. One model on several machines is not built | `iron bench swarm` |
| **Adversarial**, hostile programs | **W** on starting isolated programs against bubblewrap and Docker, **L** against a plain process, — on the rest | 2.1 [1.6, 2.6] against 6.2 [5.7, 6.6] ms. All attacks contained, but Linux contains these as well: its lead is thirty years of attackers trying, and outside review | `iron bench security`, `start` |

**Where Linux and Windows simply win:** hardware support, software, GPUs, audited cryptography (OpenSSL checks Ed25519 1.8 times as fast as well), outside review, years in use, HTTPS, containers and tools. An IronMind machine should not hold secrets on the open internet today.

## 4. Red-team report

All attacks were made on this project's own machines. "Found" means that it worked before 24 December 2026 and has a fix and a test now.

| # | Attack | Target | Expected defence | Containment | Blast radius | Proof | What remains |
|---|---|---|---|---|---|---|---|
| 1 | Read or write kernel memory | Page tables | Fault, job ends | 1.6 to 2.2 ms | The job | `read-kernel` and 5 more | Bugs in `kernel/src/user.rs` |
| 2 | Meltdown and its relatives | Processor | Kernel not mapped, buffers cleared | Nothing to read | None expected | Layout of the tables, `mem` | No leak test was run: **unproven**. A program's own last `rax`, `rcx` and `rip` stay on the core's gate, which is in other programs' tables |
| 3 | Steer the kernel's branches (Spectre v2) | Processor | IBRS on every way in, IBPB between programs | None needed | The kernel's memory | The code, no exploit tried: **unproven** | Threads that share a core; processors without IBRS |
| 4 | Listen to the cache | Processor | Clock in steps of 4,096 cycles | 5.3 ms | Keys or text of others | `clock` | A counting thread is a clock as well |
| 5 | **Found:** files without end | Kernel heap | Refused | Refused after 50,996 held or 1,122 direct files | Was: the whole system | `many-files` | Lists of huge folders are refused as well |
| 6 | **Found:** many tiny blocks, endless text, a file larger than the kernel's heap | Kernel heap | Refused, or the job ends | 90/90, 2.7 to 64.6 ms | Was: the whole system | `many-blocks`, `long-text`, `endless-text` | A kernel allocation that fails stops the system by design. Known ways there are closed, and calls end the program when little is left |
| 7 | **Found:** one call that prints for minutes | Scheduler | Stopped in the middle | Within a tick | Was: one core | `flood` | Text is slow on a serial port |
| 8 | **Found:** read another job's bytes through an agent's answer | Kernel statics | Nothing of a job is kept in a job's memory | None | Was: bytes of a later program | `test.py chat` | Same mistake elsewhere: the kernel now counts such blocks and tests fail on one |
| 9 | **Found:** a string freed twice after an app ended | Kernel heap | Kept on the kernel's heap | None | Was: the whole system | 60 apps in a row | |
| 10 | **Found:** take the model's memory speed | Memory bus | The kernel notices and holds the others back | Under a second | Was: chat at 13% of its speed | `flood-memory` | Kernel and shell work is not held back |
| 11 | Leave the WebAssembly sandbox | `wasmi`, host calls | Traps, bounds | 1.5 to 1.6 ms | The app | `bomb.wasm`, `deep.wasm`, 18 tests | The interpreter runs in ring 0: a bug in it would be a bug in the kernel |
| 12 | Leave the granted folder: `..`, absolute paths | App host | Refused | None needed | The folder | `no_path_leads_out_of_a_folder` | |
| 13 | Overdraw memory or processor budgets | Arenas, scheduler | Job ends, or waits | 30/30, 4.2 ms | The job | `take-memory`, `test.py budgets` | Jobs share the disk without a budget |
| 14 | Time the cryptography | `seal/` | Same time for all secrets | None needed | A key | `timing`: \|t\| at most 2.5 | Measured for a few pairs on one processor |
| 15 | Forge, change or replay team messages | `team/` | Signatures, keys per connection | Dropped | None | 14,590 frames, `swarm` | Whoever has the team's key is trusted. Greetings show names |
| 16 | A damaged or hostile model file | `llm/` | Refused with a reason | At loading | The chat job | 8 files, fuzzing | Poisoned weights in a valid file: use a pin |
| 17 | Prompt injection that leads to a command | Shell, `??`, `iron fix` | Words are text; changes wait for a yes | None needed | What a person accepts | C7, `test.py fix` | A person can accept without reading |
| 18 | A stolen build key | `iron-host` | A key of its own, folder limits | None | **All of the build machine's account** | Argument only | Run it in a container or as its own user |
| 19 | Guess a password from the stored list | `/etc/users` | scrypt, 16 MB for each guess | — | One user | RFC 7914 against OpenSSL | Weak passwords. Only 6 characters are asked for |
| 20 | Read the memory of a program that runs at the same time | Page tables | Fault, job ends | None | None | `read-other` beside 8 `keep-touching`, 64 times | In a virtual machine this cannot test whether a core forgets a program's translations |
| 21 | Change the system on the disk or the USB stick | Boot | None | — | **Everything** | — | No signed boot, no encrypted disk |

**Seen once and not explained:** in 1 of about 20 runs of the whole table, the harmless program started right after attack 5 did not report a normal end. The kernel went on, and the next programs ran. The test now keeps what that program said, and it has not happened in the 17 runs since.

## 5. Assurance plan

**Invariants, and what stands behind each today**

| Invariant | Today | Next |
|---|---|---|
| A job touches only its own arena | Attacks, 30 runs each | Kani: `Program::check` and `check_out` accept a range only if all of it is the job's |
| Memory changes hands only when cleared | Test `old-memory`, a count of late frees | Kani: `Pool::take`, `give` and `clear_one` never give out a piece twice or unclean |
| Page tables open only the program's pages | Attacks | Kani on `user::walk` with a model of tables; review by a second person |
| A budget is never exceeded | Tests | Kani: `Heap` sizes with overflow |
| Held changes are accepted as a whole or not at all | Test cuts the power after every single write | Same with random orders of writes |
| No secret decides a branch or an index | `dudect`-style timing | A tool that reads the machine code |

**Where it stands**

| Measure | Now | Goal |
|---|---|---|
| `unsafe` blocks with a written reason | 240 of 240 | all, checked by a command |
| `unsafe` blocks proven | 0% | the 20 around `Program` and `Pool` first |
| Critical paths proven | 0% | the four Kani rows above |
| Crates without any `unsafe` | 8 of 17: `aid`, `bench`, `host`, `pack`, `pe`, `team`, `ui`, `wasm` | no new `unsafe` outside kernel, llm, ai and rt |
| Fuzzing | 1 hours over 6 targets, no coverage feedback | 24 hours per target with coverage |
| Time without failure | 30 minutes, 16,540 programs, no halt, 73 KB | 72 hours, then 30 days on a PC. No MTBF can be stated from this |
| Outside review | none | one person who is not the author, `user.rs` and `seal/` first |

Kani and `cargo-fuzz` are not installed on this laptop, and neither is a coverage build. Both come first in phase 1.

## 6. Optimization roadmap

### Findings

| # | Bottleneck or hole | Change | Files | Effect | Check |
|---|---|---|---|---|---|
| F1 | 4 programs that flood the memory leave a chat 5.5 of 41 tokens/s, and no processor budget shows it | While the model writes, the kernel now and then holds other jobs back for 0.2 s. If the model gets 1.5 times faster, they stay held back | `ai/src/yielding.rs`, `kernel/src/{chat,sched}.rs` | **Done.** 32.8 [31.6, 33.5] tokens/s | `./iron bench aisec` |
| F2 | Files without end halt the kernel | The file system is told how much memory is left, and refuses | `fs/src/{lib,held}.rs`, `kernel/src/storage.rs` | **Done.** Refused after 50,996 held or 1,122 direct files | `./iron bench security` |
| F3 | A failed allocation inside a call halts the kernel | A call ends its program when less than 1/16 of the heap is left | `kernel/src/windows.rs` | **Done** | `test.py attacks` |
| F4 | Programs can train the kernel's branches | IBRS on the way in, or once for all on newer processors | `kernel/src/{interrupts,user,sched}.rs` | **Done.** No cost that could be measured: 305 GFLOPS with it, 303 without | `tools/mixed.py`, `./iron bench start` |
| F5 | Password hashes could be guessed on a graphics card | scrypt with 16 MB; old hashes stay valid until changed | `sh/src/scrypt.rs`, `kernel/src/users.rs` | **Done** | `cargo test -p sh`, `test.py users` |
| F6 | A job killed inside a kernel call left the call's result on the kernel's heap | The call gives it back first | `kernel/src/sched.rs` | **Done** | `test.py attacks` |
| F7 | One chat waits for memory: 293 MB for each token | Guess up to 7 tokens ahead instead of 4 where text repeats | `llm/src/lib.rs` | *Estimate:* up to 1.5 × when editing code, nothing for new text | `race.py` with an editing question |
| F8 | The interpreter runs in ring 0 at a third of the speed it could have | Run it in ring 3 as a program | `wasm/`, `programs/` | *Estimate:* 760 to 250 ms on the test app, and a second wall | `./iron bench aisec`, `test.py apps` |
| F9 | Ed25519 is 1.8 times slower than OpenSSL | Tables of precomputed points for checking only | `seal/src/curve.rs` | *Estimate:* 2 × | `./iron bench crypto` |
| F10 | A job must fit into one block of memory | Several blocks behind one range of addresses | `kernel/src/{memory,user,nvme}.rs` | *Estimate:* 4 GB PC from 1.5 to 3.5 GB for one job | `mem` |
| F11 | Sealing data ran one ChaCha20 block at a time: 443 MB/s, 18% of OpenSSL | It uses the AVX2 code for eight blocks that only the benchmark app had | `seal/src/{chacha,aead}.rs` | **Done.** 1,021 MB/s. What is left is Poly1305, one block at a time | `./iron bench crypto` |
| F12 | A line on the serial port takes 5 to 9 ms in a virtual machine, because each byte leaves it once. The console's lock is held meanwhile, with interrupts off. Sending 16 bytes with one instruction was tried: 5 to 14% faster, not worth it | Keep the text in a buffer that a task of its own empties | `kernel/src/console.rs` | *Estimate:* 0.1 ms for each line until the buffer is full. Only for machines with a serial port | `test.py windows`, `./iron bench desk` with a program that prints |
| F13 | Page tables of their own for programs (against Meltdown) make the processor forget its translations at every way in and out. Jobs that start work on all cores many times a second pay for it: 305 GFLOPS on matrix products with them, 344 without, medians of 9. Checksums lose about 8%. Hashing, memory and model speed lose nothing that could be measured | Keep the translations of programs and kernel apart by tags (PCID), as Linux does | `kernel/src/{user,cpu,interrupts}.rs` | **Tried and taken out.** The attack that should catch a forgotten clearing did not catch one that was left out on purpose, not even in three sharper forms. In a virtual machine nothing here can show that it is safe | A real PC, `keep-touching` with `read-other` |
| F14 | After each key the kernel looked for more keys 1,000 times a second for 2 s. In a virtual machine that slowed whatever a command started: 315 GFLOPS instead of 355, checksums 91 instead of 106 GB/s, medians of 14 | Half a second is enough | `kernel/src/interrupts.rs` | **Done.** Keys show as fast as before | `tools/suite.py`, `./iron bench desk` |
| F15 | Idle cores never stayed asleep. Each tick, 100 a second, woke them and started their 5 ms of waiting for new work again, so an idle system used half of every core: 155 to 242% of one core with 4 cores, 557% with 12. The check for disturbed runs found it, by calling every run of IronMind disturbed. The published version had the fault as well, and it slowed Linux whenever both were measured side by side | A tick alone no longer starts the wait again | `kernel/src/smp.rs` | **Done.** 6% of one core with 4 cores, 14% with 12. F4, F13 and F14 were measured before it | `python3 test.py budgets` |
| F16 | The Review window kept the memory of its longest list. If the desktop looked while a program held thousands of new files, 300 to 500 KB stayed in the kernel's heap, and up to about 4 MB could. It happened in about half of the runs, and the endurance test could not see it, since it does not make files without end | The list is thrown away, not emptied | `ui/src/review.rs` | **Done** | `cargo test -p ui`, `./iron bench security` |

### Priority

Impact and confidence from 1 to 5, divided by risk from 1 to 5.

| Rank | Finding | Impact | Confidence | Risk | Score |
|---|---|---|---|---|---|
| 1 | F2 files without end | 5 | 5 | 1 | 25 |
| 2 | F15 idle cores that sleep | 5 | 5 | 1 | 25 |
| 3 | F3 last wall for calls | 4 | 5 | 1 | 20 |
| 4 | F1 hold back what slows the model | 5 | 5 | 2 | 12.5 |
| 5 | F5 passwords | 2 | 5 | 1 | 10 |
| 6 | F6 leak on kill | 2 | 5 | 1 | 10 |
| 7 | F11 sealing with AVX2 | 2 | 5 | 1 | 10 |
| 8 | F16 lists that give their memory back | 2 | 5 | 1 | 10 |
| 9 | F7 longer guesses | 3 | 3 | 1 | 9 |
| 10 | F4 branches | 4 | 4 | 2 | 8 |
| 11 | F14 calmer keys | 2 | 4 | 1 | 8 |
| 12 | F12 printing without waiting | 2 | 3 | 2 | 3 |
| 13 | F8 interpreter in ring 3 | 4 | 3 | 4 | 3 |
| 14 | F13 tags for page tables, on a real PC | 2 | 4 | 3 | 2.7 |
| 15 | F9 faster signatures | 1 | 4 | 2 | 2 |
| 16 | F10 memory in pieces | 3 | 3 | 5 | 1.8 |

### Phases

| Phase | Entry | Work | Exit | Gate | Rollback |
|---|---|---|---|---|---|
| **0 Harness** | — | `./iron bench`, 30 runs, fixed seeds, intervals | Every number here has a command | Two runs agree within 20% | Done |
| **1 Security** | Phase 0 | F2 to F6, F11, F14 to F16 (done), Kani on four invariants, 24 hours of fuzzing, outside review | Table A holds | No attack gets through; no speed in Table B falls by over 5% | One commit per fix, `git revert` |
| **2 Answers** | Table A holds | F7, F8 | One chat within 10% of Linux on three days | Answers stay the same to the byte | `SHORTLIST`-style switches in the engine |
| **3 Training and machines** | A second PC | Agents spread over PCs, gradients shared | 2 PCs give 1.8 × one | No false member, no unsigned byte accepted | Teams stay as they are |
| **4 AI under attack** | Phases 1 and 2 | F1 (done), disk budgets, injection tests with a tool-using agent | Table C holds | Chat keeps 60% in every row | A switch per limit |
| **5 Endurance** | Real PCs | 72 hours, then 30 days | No halt, no growth over 1 MB | One failure restarts the clock | — |

## 7. Risks

| Risk | Chance | Damage | What helps |
|---|---|---|---|
| A bug in the few lines around page tables | Medium | Total | Kani, a second reader, KPTI |
| Unaudited cryptography is wrong in a way tests miss | Medium | Team and packages | Standard vectors, OpenSSL comparison; swap in an audited library when one fits |
| Numbers from one laptop do not hold elsewhere | High | Trust | All commands are here; run them on other PCs |
| Holding jobs back hurts someone's training beside a chat | Medium | Slower job while the model writes | `run train --prio high` is left alone; it says so once in the log |
| The interpreter is in ring 0 | Low | Total | F8 |
| The build machine's key is stolen | Low | That account | Its own user or container |
| One author | High | Everything waits for them | Docs, tests, [contributing guide](../CONTRIBUTING.md) |

## 8. Dissent

- **Is "contained" a win?** The security seat wanted containment listed as a win over Linux. The strategist refused: Linux contains the same attacks, and nobody measured its times. It is listed as a first number.
- **Hold jobs back automatically?** The scheduler seat called it a surprise for whoever trains beside a chat. The AI seat pointed to 5.5 tokens/s. Settled by measuring: only jobs that make the model at least 1.5 times slower are touched, and high priority is exempt.
- **IBRS or retpolines?** Retpolines need an unstable compiler flag and leave processors with newer predictors open. IBRS won: chats and native programs start and run as fast as before, and a WebAssembly app starts about 0.3 ms later, which is within the noise.
- **Keep a faster way between kernel and programs that no test can check?** The AI seat wanted the 10% on matrix products (F13). The security seat asked for a test that fails without the clearing. There was none, so the change is out until a real PC can run one.
- **Proofs first, or outside review?** The formal seat wants Kani before anything else. The red team notes that all five serious holes were in how parts work together, where a proof of one function would have said nothing. Both are in phase 1, attacks go on every day.
- **Publish losses in the README?** One seat feared for the message. Overruled: a chat that is slower than on Linux is in the first table.
- **56 agents?** Asked for in the brief, not built: 32 agents already share the same 135.3 tokens/s, so 56 would only wait longer.

## 9. Week 1

| # | Task | Files | Who | Unblocks |
|---|---|---|---|---|
| 1 | Install Kani and prove `Program::check` | `kernel/src/windows.rs`, moved to a crate that builds on Linux | Formal seat | A5 proven |
| 2 | Prove `Pool` | `kernel/src/memory.rs`, same | Formal seat | A9, A12 |
| 3 | `cargo-fuzz` for shell, programs and disks, 24 hours each | `bench/fuzz/` | Red team | A19 |
| 4 | One PC started from USB, all of Table A | — | Author | Every row, on real hardware |
| 5 | Longer guesses, F7 | `llm/src/lib.rs` | AI seat | B1 |
| 6 | An editing question in the race | `tools/race.py` | AI seat | F7's check |
| 7 | A disk budget for jobs | `kernel/src/{storage,sched}.rs` | Scheduler seat | Attack 13 |
| 8 | Move `iron-host` into its own user or container by default | `host/`, `build.sh` | Security seat | Attack 18 |
| 9 | Ask one outside reader to look at `user.rs` and `seal/` | `kernel/src/user.rs`, `seal/` | Author | Section 5 |
| 10 | A 72-hour soak | `./iron bench soak --runs 4320` | Systems seat | A26 |

"Who" names a seat, since the project has one author. Tasks 1 and 3 need downloads.
