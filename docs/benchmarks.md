# Benchmarks: IronMind against Linux

[← Back to IronMind](../README.md)

![The Benchmark app](../screenshots/benchmark.png)

One laptop, an Intel i7-9750H with 6 cores and 12 threads. Both sides run the same Rust code, so the numbers compare the operating systems rather than the programs. IronMind runs with KVM inside Docker inside WSL2, which is two layers of virtualization. Linux is Ubuntu in WSL2, with one. Runs vary by about 10%, more when Windows is busy.

## Side by side

Same laptop, same Rust code on both sides, medians of several runs. Each row is explained below.

<p align="center"><img src="../bench/dashboard.svg" alt="IronMind against Linux: 101.5 tokens/s with 8 agents at once against 43.0, 419 GFLOPS against 362, 36.7 tokens/s in one chat against 40.4, every answer checked" width="900"></p>

| | **IronMind 0.6** | Ubuntu Linux (WSL2) | Windows 11 |
|---|---|---|---|
| Kernel | Its own, Rust | Linux, C | NT, C and C++ |
| One chat next to 4 busy programs | **40.5 tokens/s** | 21.8 tokens/s, 40.3 with `nice` | not measured ¹ |
| 8 AI agents at once, same model | **101.5 tokens/s** | 43.0 tokens/s, a process each | not measured ¹ |
| f32 matrix product, all cores | **419 GFLOPS** | 362 GFLOPS | not measured ¹ |
| ChaCha20 encryption | **19.8 GB/s** | 18.9 GB/s | not measured ¹ |
| One chat, Qwen2.5-Coder 0.5B | 36.7 tokens/s | **40.4 tokens/s**, in the same virtual machine | not measured ¹ |
| Load a 0.5B language model from disk | **0.36 s** | 0.52 s, or 0.29 s with the file already in memory | not measured ¹ |
| Memory budget for each AI job | Built in, always on | cgroups, set up by hand | Job objects, set up by hand |
| A job over budget | Stopped alone, all memory back | OOM killer picks a process | Allocation fails |
| Untrusted apps | WebAssembly sandbox, by default | Containers, by hand | AppContainer, for store apps |
| Model pinning | SHA-256 checked while loading | By hand | By hand |

¹ Windows needs the same benchmark built as a Windows program. This laptop's Smart App Control blocks unsigned programs, including Rust's own build scripts, and Windows 11 cannot turn it back on once it is off. So these stay unmeasured until the benchmark has a signed build.

IronMind wins where many agents share one model, where a chat shares the PC with busy programs, and on matrix products, and is level on most of the other tests. Linux still wins on a single chat with the PC to itself. Both sides run the same math code, so every engine speed-up helps Linux too.

## AI and security, `run bench`

Six tests, 12 cores, medians of six runs. [`tools/suite.py`](../tools/suite.py) alternates between the two and pauses IronMind's virtual machine while Linux is measured, since a running one takes processor time from it:

| Area | Test | IronMind | Linux | IronMind ÷ Linux | IronMind before round 9, same day |
|---|---|---|---|---|---|
| AI | f32 matrix product | **419.1** GFLOPS | 362.1 GFLOPS | 1.16 | 38.3 |
| AI | LLM int8 weights streamed | **14.5** GB/s | 14.1 GB/s | 1.03 | 11.8 |
| AI | memory read | 16.2 GB/s | **16.3** GB/s | 1.00 | 14.6 |
| Security | SHA-256 hashing | **1,224.9** MB/s | 1,199.8 MB/s | 1.02 | 825 |
| Security | ChaCha20 encryption | **19,845.9** MB/s | 18,894.7 MB/s | 1.05 | 1,788 |
| Security | CRC-32 integrity | 113.2 GB/s | **126.1** GB/s | 0.90 | 63.2 |

Round 9 changed the matrix product, SHA-256 and ChaCha20. The other three run the same code as before, so their differences show how much this laptop varies.

```text
f32 matrix product         IronMind ████████████████████████████  419.1 GFLOPS
                           Linux    ████████████████████████      362.1 GFLOPS
LLM int8 weights streamed  IronMind ████████████████████████████  14.5 GB/s
                           Linux    ███████████████████████████   14.1 GB/s
memory read                IronMind ████████████████████████████  16.2 GB/s
                           Linux    ████████████████████████████  16.3 GB/s
SHA-256 hashing            IronMind ████████████████████████████  1,224.9 MB/s
                           Linux    ███████████████████████████   1,199.8 MB/s
ChaCha20 encryption        IronMind ████████████████████████████  19,845.9 MB/s
                           Linux    ███████████████████████████   18,894.7 MB/s
CRC-32 integrity           IronMind █████████████████████████     113.2 GB/s
                           Linux    ████████████████████████████  126.1 GB/s
```

IronMind is ahead on matrix products and behind on CRC-32. The other four differ by no more than this laptop's noise. How it keeps up:

- IronMind has no hardware floating point outside its assembly, because the kernel is compiled for software floats. Every hot loop here is AVX2 assembly or integer code, so nothing falls back to slow software floats.
- Helper cores spin a few milliseconds between pieces of work and only then sleep. Under virtualization a wake-up costs a lot, so this keeps them cheap.
- Small array shifts and copies become calls to `memmove` without SSE. SHA-256 was 9 times slower than on Linux until its rounds were rewritten with named variables (round 4 below).

Run the same tests on any Linux, macOS or Windows machine with Rust:

    cargo run --release -p bench --example suite        # THREADS=n to choose the cores

In IronMind, type `run bench --mem 256M`, or open the Benchmark app in the dock and press **Run benchmark**. Without `--mem` a job gets 16 MB, small enough to fit in the processor's cache, so the two memory tests then say `cache read` instead of measuring memory.

## A language model: Qwen2.5-Coder 0.5B

[`tools/race.py`](../tools/race.py) asks three questions in one conversation, four runs each, medians. Each round starts with a different system, with a pause between runs, so none always gets the hottest processor. The third contestant is the kernel WSL2 runs on, booted in the same QEMU with KVM as IronMind. All three gave the same answers in every run:

| 8 cores | Loading | First word | Answers |
|---|---|---|---|
| Linux in WSL2 | 0.30 s | **0.08 s** | 36.6 tokens/s |
| Linux in the same virtual machine as IronMind | **0.29 s** | 0.09 s | **40.4** tokens/s |
| The same, reading the model from a virtual disk as IronMind does | 0.52 s | 0.09 s | 39.9 tokens/s |
| IronMind, chat in user mode, with the desktop | 0.36 s | 0.10 s | 36.7 tokens/s |

**Linux wins this one by 9%.** An earlier race the same day had 3% between them. The first two rows have the model in memory before they start; IronMind reads it from its disk and checks every byte.

**Next to other work, IronMind wins.** [`tools/mixed.py`](../tools/mixed.py) asks one chat a question alone, then again with 4 programs that keep processor cores busy. Medians of three runs:

| 8 cores | Alone | Next to 4 busy programs | Kept |
|---|---|---|---|
| IronMind | 42.8 tokens/s | **40.5 tokens/s** | **95%** |
| Linux in WSL2 | **44.4 tokens/s** | 21.8 tokens/s | 49% |
| Linux in WSL2, the 4 programs at `nice` 19 | | 40.3 tokens/s | 91% |

Part of Linux's loss comes from the engine: its threads there spin while they wait for each other, and lose their turn to the busy programs.

One cause of slow answers is found and fixed. A helper core that got the chat while it slept went on counting as asleep, so every matrix product sent all cores a wake-up, and in some answers the virtual machine spent half a core on those. What the search has ruled out, each measured: the desktop (no change with no screen at all), the virtual devices (no change with only a disk and a serial port), 4 KB pages (878 of 881 MB of the chat's memory is in 2 MB pages, and the host backs all of it with 2 MB pages), and the cost of sharing work (waiting for helper cores is 5 to 6% of an answer). A slow answer is slower everywhere, single-core code included. One idea was tried and dropped: core 0 joining the shared work as well. It gave every share all 7 other cores, but answers came out slower, 36.0 against 38.7 tokens/s over 12 answers each, old and new kernels alternating. A profile of each step inside both virtual machines found the same cycles spent in the model, 4.2 s against 4.4 s for the same answers, and under 20 ms outside it. Keeping the helper cores inside the program between products was also tried and dropped: 8 agents then fell from about 110 to 60 tokens/s in some runs. Help with this one is welcome, see [Join in](../README.md#join-in).

## Many agents at once

Agent systems run several conversations against one model at the same time. With `agents 8`, IronMind keeps one copy of the weights and gives each agent its own memory of its conversation. Each pass over the weights then moves up to 8 agents on by a token, so the weights are read once for all of them, where 8 separate programs read them 8 times. [`tools/agents.py`](../tools/agents.py) runs the same agents three ways, medians of three rounds:

| Agents | Linux, one process each | Linux, one process for all | IronMind, `agents` |
|---|---|---|---|
| 1 | **25.5 tokens/s** | 20.6 tokens/s | 20.3 tokens/s |
| 4 | 41.8 tokens/s, all done after 3.3 s | 53.9 tokens/s, 2.5 s | **55.1 tokens/s, 2.4 s** |
| 8 | 43.0 tokens/s, all done after 8.2 s | 97.0 tokens/s, 3.6 s | **101.5 tokens/s, 3.4 s** |

Tokens per second count every agent's answer together. Each agent asks one of the three questions above, with the same seed everywhere.

**It is also a test.** For each agent, an FNV-1a checksum of its answer must match in all three setups, and it must match the question asked alone. All answers matched byte for byte, IronMind against Linux included. The engine's own test, `agents_answer_as_if_each_asked_alone`, checks the same for 11 agents in groups, with and without sampling.

Linux gets the same gain when one process uses the engine's `ask_all`, as the middle column shows. The difference is what each system does by default: on IronMind every chat goes through the one model job, while on Linux each agent is usually a program of its own. The 1-agent row is a single answer of 7 tokens, so mostly the time to read the question.

A chat's memory is sized to the PC, and agents now split it between them. Before, `agents 8` in a chat with a long memory asked for eight times as much and ended the model.

## The engine, round by round

<details>
<summary><b>How IronMind got faster, round by round</b></summary>

**Round 10: loading in half the time, and no more storms of wake-ups.** Both fixes are in IronMind itself, not in the engine:

- **Sleeping cores** are now a bit per core, cleared as soon as the core gets a task. See the race above.
- **Clearing memory.** A job's memory is cleared on every core, and a program no longer clears again what it got clean. Loading went from 0.7 s to 0.36 s.

**Round 9: agents about twice as fast, matrix products 11 times.** All of it is in the shared engine, so Linux gains the same:

- **Weights unpacked once for all agents.** The kernels for packed weights unpacked every weight again for each of the 8 tokens in a pass. They now keep 256 unpacked weights in registers and run all 8 tokens past them. The sums are the same to the bit.
- **Prompts read together.** Agents' prompts start the same way. That start is read once and copied, and the rest of all prompts share passes.
- **Attention and the vocabulary's shortlist** now run on one core per token instead of one core for all.
- **Matrix product:** 6 rows by 16 columns at a time, with the 96 sums in registers, instead of a row at a time through memory. The same results to the bit.
- **ChaCha20:** eight blocks at once with AVX2, 11 times as fast. **SHA-256:** rounds unrolled, with the BMI2 rotations where the processor has them, about 30% faster on one core.

On Linux, old and new engines alternating with 8 agents: 53 to 62 tokens/s before, 111 to 118 after, with the same answers. One chat stays as it was: it waits for memory, not for the processor.

**Round 8: Q6_K and Q4_K as the file packs them, 10% faster again.** Each token now reads about 293 MB, down from 317:

- **Q6_K, now exact.** Half the layers' down matrices used to be rounded to 8 bits plus a factor per 32, 9 bits a weight. They now keep the file's 6-bit values: the low 4 bits in the usual layout and the top 2 bits beside them, a scale per 16 weights and a factor per 256, 6.6 bits a weight. A new kernel works out `scale · (q − 32) · x` per 16 weights with integer instructions only, then applies the factor once per 256 weights. These weights are now exactly what the file says, so answers changed slightly, toward the model as published.
- **Q4_K's factors from the file's bytes.** Each block of 32 kept its factor `d · level` and offset `dmin · min` as two 4-byte floats. It now keeps the 6-bit level and min as a byte each, with `d` and `dmin` once per 256 weights, and the kernel multiplies them as it reads: 4.75 bits a weight instead of 6. It's the same multiplication the loader did, so the answers came out bit for bit the same.

Old and new builds alternating on this laptop, the same engine on Linux: 40 to 43 tokens/s before and 44 to 48 after, in the runs the laptop left alone. All 20 coding questions again gave byte-for-byte the same answers as with every vocabulary row exact.

**Round 7: answers 15% faster, from fewer bytes per token.** Answers spend 94% of their time reading weights, and the engine already read them at 13 of the laptop's 16.4 GB/s. So this round reads fewer bytes, without changing a single weight: about 317 MB per token instead of 375.

- **The vocabulary's first guess from 2 bits.** A third copy of the vocabulary keeps only the top 2 bits of each weight: 34 MB more memory. The guess `factor · (64 t − 96.5)` reads a quarter of the bytes. The 2,048 best guesses, up from 256, then get their exact score on every core. Over 161 tokens of answers, the guess ranked the 40 most likely tokens among its top 426, so 2,048 leaves a margin of nearly 5. A worst-case bound per row was tried as a proof and kept nearly every row, so this stays measured, not proven.
- **Factors as half floats.** Q4_0, Q5_0 and Q8_0 keep each block's factor as a 2-byte half float in the file. The engine widened them to 4-byte floats. It now keeps the file's own bits, and the assembly widens them with `vcvtph2ps` as it reads them. That's 2 bytes less per 32 weights, exact by construction. Q4_K's factors are products and stay 4 bytes.

The same engine on Linux, 8 threads, with the old and new builds run alternately on this laptop: 36 to 39 tokens/s before and 41 to 44 after, in the runs the laptop left alone. Every run gave the same answers. On 20 coding questions, all 20 answers came out byte for byte the same as with every vocabulary row scored exactly (`SHORTLIST=0`), 14 KB of text.

**Round 6: loading four times faster.** Measured inside IronMind, loading spent its time on one core while the others waited. Each fix keeps every weight the same, and the answers to the test questions stayed byte for byte the same:

- **Checksum:** every file read is checked with CRC-32. It now folds 64 bytes a step with carry-less multiplication (PCLMULQDQ, the method zlib and Linux use) instead of tables: 0.20 s became 0.03 s.
- **Order of factors:** a second pass put each matrix's factors in the order the assembly reads them, on one core. Conversion now writes them in that order directly, on every core: 0.23 s saved.
- **Clearing memory:** about 400 MB of new matrices were filled with zeros, then overwritten. They are now left as they are until converted, which fills every value: 0.17 s saved. The two 1 MB read buffers are kept from one matrix to the next.
- **Q6_K:** one integer division per weight became a multiplication by a rounded-up inverse, exact for every value Q6_K can hold (checked for every divisor). The vocabulary split now runs without bounds checks. On one core, the two formats went from 1.1 s to 0.67 s.

Linux gains from the last three as well, since it runs the same engine.

**Answers:** IronMind keeps the model in 1 GB pages, and the host backs its memory with 2 MB pages, so the nested virtual machine costs little. Both systems read about 375 MB of weights per token from memory, close to what this laptop's memory delivers, so neither can go much faster without reading fewer bytes.

**Bytes per token, the limit on both systems.** Every token reads the weights from memory, at 15 to 17 GB/s on this laptop. Round 5 cuts what it reads from 556 MB to about 375 MB, without changing a single weight:

| Weights | In the file | Round 4 | Round 5 | Rounds 7 and 8 |
|---|---|---|---|---|
| q, k, output, gate, up, half of v | Q5_0, 5.5 bits | 9 bits | 6 bits, packed as in the file | 5.5 bits, factors as half floats |
| down, half the layers | Q4_K, 4.5 bits | 9 bits, rounded | 6 bits, now exact | 4.75 bits |
| down, other half | Q6_K, 6.6 bits | 9 bits, rounded | 9 bits, rounded | 6.6 bits, now exact |
| vocabulary, 151,936 × 896 | Q8_0, 8.5 bits | 9 bits, 153 MB | 5 bits for a guess, 85 MB, then 256 rows exact | 2.5 bits for a guess, 42 MB, then 2,048 rows exact |

- **Packed weights.** A block of 32 weights is `factor × q − offset`, with q in 4 bits, plus a fifth bit for Q5_0. A row times a vector is `Σ x_scale · (factor · Σ q·x − offset · Σ x)`, and the sums Σx are worked out once per vector, not once per row. The assembly unpacks the 4-bit values with two AND instructions and multiplies them with `vpmaddubsw`, 64 values at a time.
- **The vocabulary in halves.** Each 8-bit weight is exactly `16 h + l`, with h and l of 4 bits each, kept in two separate planes. The high halves alone estimate every token's score: `factor · (16 Σ h·x + 7.5 Σ x)`. That reads half the bytes, and its error is at most 7.5 × factor × Σ|x| per block. The 256 best guesses then get their exact score from both halves, and every other token scores −∞. Answers use the 20 most likely tokens. Over 20 coding questions, the guess always ranked the 40 most likely among its top 80, so 256 leaves a wide margin. The answers to all 20 came out byte for byte the same as with every row exact, about 16 KB of text. This is measured, not proven: if answers ever differ, the margin can be raised. Round 7 takes the same idea down to 2 bits.

Earlier rounds, all still in place:

1. **Disk:** NVMe reads go straight into the model's memory, 8 commands of 512 KB per doorbell, while the other cores convert the previous megabyte. The checksum runs on every core and is combined with GF(2) arithmetic.
2. **Math:** softmax, attention and the search for the most likely tokens moved from software floats into AVX2 assembly.
3. **Cores:** helpers spin between tokens instead of sleeping. QEMU allocates the guest's memory before boot, as a real machine has it.
4. **Batches:** the question is read 8 tokens per pass over the weights, each 48 KB piece of a matrix staying in the cache for all 8, so the first word comes 4 times sooner. Drafting guesses up to 4 tokens from earlier in the conversation and checks them in the same pass, keeping answers bit for bit the same; the engine measures what an extra token costs and drafts only when it pays.

</details>

## The desktop, teams and app starts

Measured on 24 December 2026 in QEMU with KVM, for the [interface and speed plan](interface-and-speed-plan.md), which has the details:

| | IronMind |
|---|---|
| Key press to screen at 1920 by 1080 | about 13 to 18 ms, at worst about 48 ms |
| Start a sandboxed app, run it and end it | 17.7 ms (16.0 to 18.7) |
| A command to one other machine | 27 to 59 ms |
| A command to 11 other machines, all in virtual machines on one laptop | 59 ms |

Linux was not measured on these.
