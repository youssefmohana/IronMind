//! Whole-model tests on a tiny made-up model.

use super::*;

struct Memory<'a>(&'a [u8], usize);

impl Source for Memory<'_> {
    fn size(&self) -> u64 {
        self.0.len() as u64
    }
    fn read(&mut self, buf: &mut [u8]) -> Result<(), &'static str> {
        buf.copy_from_slice(&self.0[self.1..][..buf.len()]);
        self.1 += buf.len();
        Ok(())
    }
}

fn text(out: &mut Vec<u8>, s: &str) {
    out.extend((s.len() as u64).to_le_bytes());
    out.extend(s.as_bytes());
}
fn key(out: &mut Vec<u8>, name: &str, kind: u32) {
    text(out, name);
    out.extend(kind.to_le_bytes());
}

/// A working model file with random weights: width 32, 2 layers.
fn tiny() -> Vec<u8> {
    let (width, hidden, heads, shared) = (32usize, 64usize, 2usize, 1usize);
    let mut tokens: Vec<String> = Vec::new();
    let mut next = 256;
    for b in 0..=255u32 {
        let c = if matches!(b, 33..=126 | 161..=172 | 174..=255) { b } else { next += 1; next - 1 };
        tokens.push(char::from_u32(c).unwrap().into());
    }
    tokens.extend(["he", "ll", "hell", "<|im_start|>", "<|im_end|>", "<|endoftext|>"].map(String::from));
    let vocabulary = tokens.len();

    let group = width / heads * shared;
    let mut tensors = vec![("token_embd.weight".to_string(), width, vocabulary, 8u32)];
    for i in 0..2 {
        for (name, cols, rows, format) in [
            ("attn_norm.weight", width, 1, 0),
            ("attn_q.weight", width, width, 8),
            ("attn_k.weight", width, group, 8),
            ("attn_v.weight", width, group, 8),
            ("attn_q.bias", width, 1, 0),
            ("attn_k.bias", group, 1, 0),
            ("attn_v.bias", group, 1, 0),
            ("attn_output.weight", width, width, 8),
            ("ffn_norm.weight", width, 1, 0),
            ("ffn_gate.weight", width, hidden, 8),
            ("ffn_up.weight", width, hidden, 8),
            ("ffn_down.weight", hidden, width, 8),
        ] {
            tensors.push((format!("blk.{i}.{name}"), cols, rows, format));
        }
    }
    tensors.push(("output_norm.weight".into(), width, 1, 0));

    let mut f = Vec::new();
    f.extend(b"GGUF");
    f.extend(3u32.to_le_bytes());
    f.extend((tensors.len() as u64).to_le_bytes());
    f.extend(15u64.to_le_bytes());
    for (name, value) in [("general.architecture", "qwen2"), ("tokenizer.ggml.model", "gpt2"), ("tokenizer.ggml.pre", "qwen2"), ("general.name", "tiny")] {
        key(&mut f, name, 8);
        text(&mut f, value);
    }
    for (name, v) in [("embedding_length", width), ("feed_forward_length", hidden), ("attention.head_count", heads), ("attention.head_count_kv", shared), ("block_count", 2), ("context_length", 16384)] {
        key(&mut f, &format!("qwen2.{name}"), 4);
        f.extend((v as u32).to_le_bytes());
    }
    for (name, v) in [("rope.freq_base", 10000.0f32), ("attention.layer_norm_rms_epsilon", 1e-6)] {
        key(&mut f, &format!("qwen2.{name}"), 6);
        f.extend(v.to_le_bytes());
    }
    key(&mut f, "tokenizer.ggml.tokens", 9);
    f.extend(8u32.to_le_bytes());
    f.extend((vocabulary as u64).to_le_bytes());
    tokens.iter().for_each(|t| text(&mut f, t));
    key(&mut f, "tokenizer.ggml.token_type", 9);
    f.extend(5u32.to_le_bytes());
    f.extend((vocabulary as u64).to_le_bytes());
    (0..vocabulary).for_each(|i| f.extend((if i < 259 { 1u32 } else { 3 }).to_le_bytes()));
    key(&mut f, "tokenizer.ggml.merges", 9);
    f.extend(8u32.to_le_bytes());
    f.extend(3u64.to_le_bytes());
    ["h e", "l l", "he ll"].iter().for_each(|m| text(&mut f, m));

    let size = |cols: usize, rows: usize, format| if format == 0 { cols * 4 } else { cols * rows / 32 * 34 };
    let mut offset = 0;
    for (name, cols, rows, format) in &tensors {
        text(&mut f, name);
        f.extend((if *rows == 1 { 1u32 } else { 2 }).to_le_bytes());
        f.extend((*cols as u64).to_le_bytes());
        if *rows != 1 {
            f.extend((*rows as u64).to_le_bytes());
        }
        f.extend(format.to_le_bytes());
        f.extend((offset as u64).to_le_bytes());
        offset = (offset + size(*cols, *rows, *format)).next_multiple_of(32);
    }
    let mut rng = Rng(5);
    for (_, cols, rows, format) in &tensors {
        f.resize(f.len().next_multiple_of(32), 0);
        if *format == 0 {
            (0..*cols).for_each(|_| f.extend((1.0 + 0.1 * rng.uniform()).to_le_bytes()));
        } else {
            for _ in 0..cols * rows / 32 {
                f.extend(0x1C00u16.to_le_bytes()); // 2^-8
                (0..32).for_each(|_| f.push((rng.uniform() * 127.0) as i8 as u8));
            }
        }
    }
    f
}

fn load(file: &[u8]) -> Result<Chat, Error> {
    ai::simd::detect();
    Chat::load(&mut Memory(file, 0), 160, Settings { temperature: 0.0, ..Settings::new(1) }, |_| {})
}

#[test]
fn tokens_merge_in_order() {
    let mut chat = load(&tiny()).unwrap();
    let (tokens, _) = chat.inspect("hello <|im_end|>", 1);
    let bytes: Vec<&[u8]> = tokens.iter().map(|t| chat.token_bytes(*t)).collect();
    assert_eq!(&bytes[..2], [b"hell".as_slice(), b"o"]);
    assert_eq!(bytes.concat(), b"hello <|im_end|>");
    assert!(!tokens.contains(&chat.end), "text must not turn into control tokens");
}

#[test]
fn the_conversation_is_remembered_and_limited() {
    let mut chat = load(&tiny()).unwrap();
    let (used, limit) = chat.usage();
    assert!(used < limit);
    let mut parts = 0;
    let end = chat.ask("x", |s| {
        parts += matches!(s, Step::Text(_)) as usize;
        parts < 2
    });
    assert!(matches!(end, End::Stopped | End::Finished), "{end:?}");
    assert!(parts > 0 && chat.talk.position > used, "nothing was read or written");
    // Asking on must end in "full" and never go past the limit.
    for _ in 0..20 {
        chat.ask("y", |_| true);
        assert!(chat.talk.position <= limit);
    }
    assert_eq!(chat.ask("y", |_| true), End::Full);
    chat.reset();
    assert_ne!(chat.ask("", |s| matches!(s, Step::Reading(..))), End::Full);
}

#[test]
fn earlier_tokens_influence_the_result() {
    let mut chat = load(&tiny()).unwrap();
    let a = chat.inspect("abc", 3).1;
    assert_eq!(a, chat.inspect("abc", 3).1, "same input, same result");
    assert_ne!(a, chat.inspect("xbc", 3).1);
    assert_ne!(a, chat.inspect("bac", 3).1, "order matters");
}

#[test]
fn damaged_files_give_errors() {
    let good = tiny();
    for cut in (0..good.len()).step_by(97) {
        assert!(load(&good[..cut]).is_err(), "cut at {cut}");
    }
    // A flipped byte may go unnoticed in the weights, but must never crash.
    let mut rng = Rng(9);
    for at in (0..good.len().min(12_000)).step_by(11) {
        let mut bad = good.clone();
        bad[at] ^= 1 << ((rng.uniform() + 1.0) * 3.9) as u8;
        let _ = load(&bad);
        let _ = memory_needed(&mut Memory(&bad, 0), 160);
    }
}

#[test]
fn needed_memory_covers_weights_and_cache() {
    let file = tiny();
    let small = memory_needed(&mut Memory(&file, 0), 1).unwrap();
    let large = memory_needed(&mut Memory(&file, 0), 101).unwrap();
    // Keys and values: 2 layers, 16 wide, 4 bytes each.
    assert_eq!(large - small, 100 * 2 * 16 * 2 * 4);
    assert!(small > file.len());
}

#[test]
fn top_values_are_sorted() {
    assert_eq!(top(&[1.0, 5.0, 3.0, 5.0, 0.0], 3), [(1, 5.0), (3, 5.0), (2, 3.0)]);
}

#[test]
fn top_by_blocks_matches_top() {
    ai::simd::detect();
    let mut rng = Rng(5);
    for (len, count) in [(1000, 20), (151_936, 20), (130, 1), (64, 3), (5, 10), (0, 3)] {
        // Coarse values, so ties happen, including across blocks.
        let values: Vec<f32> = (0..len).map(|_| (rng.uniform() * 50.0).round()).collect();
        assert_eq!(top_by_blocks(&values, count), top(&values, count), "{len} values, top {count}");
    }
}

#[test]
fn a_batch_gives_the_scores_of_single_steps() {
    let file = tiny();
    let (mut one, mut all) = (load(&file).unwrap(), load(&file).unwrap());
    let tokens = one.inspect("hello abc <|im_end|>", 1).0;
    let tokens = &tokens[..tokens.len().min(crate::model::BATCH)];
    let singles: Vec<Vec<f32>> = tokens
        .iter()
        .enumerate()
        .map(|(i, &t)| {
            one.model.step(t, i, true);
            one.model.logits(0).to_vec()
        })
        .collect();
    all.model.steps(tokens, 0, tokens.len());
    for (j, single) in singles.iter().enumerate() {
        assert_eq!(all.model.logits(j), &single[..], "token {j}");
    }
}

#[test]
fn drafting_changes_nothing_in_the_answer() {
    let file = tiny();
    let mut drafted = 0;
    for temperature in [0.0, 0.9] {
        let answers: Vec<Vec<u8>> = [0, 7]
            .iter()
            .map(|&drafts| {
                let settings = Settings { temperature, ..Settings::new(3) };
                let mut chat = Chat::load(&mut Memory(&file, 0), 160, settings, |_| {}).unwrap();
                chat.drafts = drafts;
                let mut out = Vec::new();
                for q in ["abc abc abc abc", "hello hello hello", "x"] {
                    chat.ask(q, |s| {
                        if let Step::Text(t) = s {
                            out.extend_from_slice(t);
                        }
                        out.len() < 300
                    });
                    out.push(b'|');
                }
                drafted += chat.drafted;
                out
            })
            .collect();
        assert!(answers[0].len() > 10, "too short to tell: {:?}", answers[0]);
        assert_eq!(answers[0], answers[1], "temperature {temperature}");
    }
    assert!(drafted > 0, "no draft was kept, so nothing was tested");
}

#[test]
fn agents_answer_as_if_each_asked_alone() {
    let file = tiny();
    // More questions than one pass holds, so agents share passes in groups.
    let questions: Vec<String> = (0..11).map(|i| ["abc abc", "hello", "x", "hello abc"][i % 4].repeat(1 + i / 4)).collect();
    let questions: Vec<&str> = questions.iter().map(|q| q.as_str()).collect();
    for temperature in [0.0, 0.9] {
        let settings = || Settings { temperature, ..Settings::new(5) };
        let alone: Vec<Vec<u8>> = questions
            .iter()
            .map(|q| {
                let mut chat = Chat::load(&mut Memory(&file, 0), 160, settings(), |_| {}).unwrap();
                let mut out = Vec::new();
                chat.ask(q, |s| {
                    if let Step::Text(t) = s {
                        out.extend_from_slice(t);
                    }
                    out.len() < 200
                });
                out
            })
            .collect();
        let mut chat = Chat::load(&mut Memory(&file, 0), 160, settings(), |_| {}).unwrap();
        let mut together = vec![Vec::new(); questions.len()];
        chat.ask_all(&questions, 5, |i, t| {
            together[i].extend_from_slice(t);
            together[i].len() < 200
        });
        assert!(alone.iter().any(|a| a.len() > 10), "too short to tell");
        assert_eq!(together, alone, "temperature {temperature}");
        // The chat starts a new conversation of its own afterwards.
        let mut alone_again = Vec::new();
        chat.ask(questions[0], |s| {
            if let Step::Text(t) = s {
                alone_again.extend_from_slice(t);
            }
            alone_again.len() < 200
        });
        assert_eq!(alone_again, alone[0]);
    }
}

#[test]
fn agents_share_the_memory_of_the_chat() {
    let file = tiny();
    let mut model = Chat::load(&mut Memory(&file, 0), usize::MAX, Settings::new(5), |_| {}).unwrap().model;
    let whole = model.context;
    assert!(whole >= 16 << 10, "too short to split");
    let one = model.memory();
    model.set_talks(8);
    assert_eq!((model.talks(), model.context, model.memory()), (8, whole / 8, one));
    // Only when that leaves too little for an answer is more taken.
    model.set_talks(whole / 1024);
    assert_eq!((model.context, model.memory()), (2048, 2 * one));
    model.set_talks(1);
    assert_eq!((model.talks(), model.context, model.memory()), (1, whole, one));
}

#[test]
fn drafting_follows_its_costs() {
    use crate::Drafting;
    let mut d = Drafting::START;
    assert_eq!(d.best(4), 0, "first a plain pass");
    d.passed(1, 40_000);
    assert_eq!(d.best(4), 1, "then one draft, to learn its cost");
    // Cheap extra tokens, as on many cores: drafting pays.
    d.passed(2, 44_000);
    assert!(d.best(4) >= 2, "{d:?}");
    // Drafts that are always wrong: it stops, then tries again much later.
    for _ in 0..100 {
        d.checked(2, 0);
    }
    assert_eq!(d.best(4), 0, "{d:?}");
    for _ in 0..300 {
        d.checked(0, 0);
    }
    assert!(d.best(4) > 0, "{d:?}");
    // Expensive extra tokens, as in an emulator: never worth it at even odds.
    let mut slow = Drafting { one: 40_000.0, more: 38_000.0, kept: 0.5 };
    assert_eq!(slow.best(4), 0);
    slow.kept = 0.97;
    assert!(slow.best(4) > 0, "nearly sure drafts pay even there");
}

/// Where loading time goes, per number format, on one core. MODEL=path.
#[test]
#[ignore]
fn load_profile() {
    let Ok(path) = std::env::var("MODEL") else { return };
    let bytes = std::fs::read(path).unwrap();
    let mut src = Memory(&bytes, 0);
    let mut s = gguf::Stream::new(&mut src);
    let t = std::time::Instant::now();
    let h = gguf::read_header(&mut s, true).unwrap();
    println!("header {:?}", t.elapsed());
    let mut per: std::collections::BTreeMap<u32, (std::time::Duration, usize)> = Default::default();
    for tensor in &h.tensors {
        let (cols, rows) = (tensor.cols, tensor.rows);
        if rows < 2 {
            continue;
        }
        let t = std::time::Instant::now();
        tensor.matrix(&mut s, rows, cols).unwrap();
        let e = per.entry(tensor.format()).or_default();
        e.0 += t.elapsed();
        e.1 += rows * cols;
    }
    for (f, (d, n)) in per {
        println!("format {f}: {:?} for {} M values, {:.1} ns each", d, n >> 20, d.as_nanos() as f64 / n as f64);
    }
    let t = std::time::Instant::now();
    let _ = tokenizer::Tokenizer::new(&h.tokens, &h.token_types, &h.merges).unwrap();
    println!("tokenizer {:?}", t.elapsed());
}
