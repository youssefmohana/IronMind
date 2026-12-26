//! Try a model on the host.
//!   chat <model.gguf> ask "question" ["follow-up" ...]
//!   chat <model.gguf> inspect "raw text" ...      prints JSON for each text
//!   chat <model.gguf> agents "question" ...       answers all at once, one agent each
//! THREADS=n uses n cores (default: all), the way RustOS shares work between its cores.

use llm::{Chat, End, Settings, Source, Step};
use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::time::Instant;

struct Disk(BufReader<File>, u64);

impl Source for Disk {
    fn size(&self) -> u64 {
        self.1
    }
    fn read(&mut self, buf: &mut [u8]) -> Result<(), &'static str> {
        self.0.read_exact(buf).map_err(|_| "could not read the file")
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let file = File::open(&args[0]).expect("model file");
    let size = file.metadata().unwrap().len();
    ai::simd::detect();
    let threads = std::env::var("THREADS").ok().and_then(|t| t.parse().ok());
    ai::pool::start(threads.unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get())) - 1);
    let start = Instant::now();
    // The settings RustOS's chat uses, so benchmarks compare like with like.
    let settings = Settings::new(1);
    let mut chat = Chat::load(&mut Disk(BufReader::new(file), size), 8 * 2048, settings, |_| {}).expect("load");
    eprintln!("loaded in {:.2} s", start.elapsed().as_secs_f32());
    if let Ok(n) = std::env::var("SHORTLIST") {
        chat.set_shortlist(n.parse().expect("SHORTLIST is a number"));
    }
    chat.set_clock(|| {
        static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        START.get_or_init(Instant::now).elapsed().as_micros() as u64
    });

    if args[1] == "agents" {
        agents(&mut chat, &args[2..]);
        return;
    }
    for text in &args[2..] {
        if args[1] == "inspect" {
            let (tokens, best) = chat.inspect(text, 5);
            let best: Vec<String> = best.iter().map(|(t, v)| format!("[{t}, {v}]")).collect();
            println!("{{\"tokens\": {tokens:?}, \"best\": [{}]}}", best.join(", "));
            continue;
        }
        let (start, mut first, mut count, drafted) = (Instant::now(), None, 0, chat.drafted);
        let end = chat.ask(text, |s| {
            if let Step::Text(t) = s {
                first.get_or_insert_with(|| start.elapsed());
                count += 1;
                std::io::stdout().write_all(t).unwrap();
            }
            count < 300
        });
        let first = first.unwrap_or_default();
        // The first token belongs to the question, as in IronMind's chat.
        let speed = (count.max(1) - 1) as f32 / (start.elapsed() - first).as_secs_f32();
        println!();
        let drafted = chat.drafted - drafted;
        eprintln!("[{end:?}, first word after {:.2} s, then {speed:.1} tokens/s, {drafted} of {count} drafted]", first.as_secs_f32());
        assert_ne!(end, End::Full);
    }
}

/// Every question to an agent of its own, all answered at once. Prints the answers
/// in order, each as `ask` prints it, and per agent when its first word came and
/// when it finished.
fn agents(chat: &mut Chat, questions: &[String]) {
    let questions: Vec<&str> = questions.iter().map(|q| q.as_str()).collect();
    let n = questions.len();
    let start = Instant::now();
    let (mut answers, mut first, mut done) = (vec![Vec::new(); n], vec![None; n], vec![0.0; n]);
    let mut counts = vec![0; n];
    // The seed of `Settings::new(1)`, as `ask` uses.
    let ends = chat.ask_all(&questions, 1, |i, t| {
        first[i].get_or_insert_with(|| start.elapsed().as_secs_f32());
        answers[i].extend_from_slice(t);
        counts[i] += 1;
        done[i] = start.elapsed().as_secs_f32();
        counts[i] < 300
    });
    let total = start.elapsed().as_secs_f32();
    for (i, answer) in answers.iter().enumerate() {
        std::io::stdout().write_all(answer).unwrap();
        println!();
        let first = first[i].unwrap_or_default();
        // FNV-1a, as IronMind's `agents` logs it, to compare answers.
        let sum = answer.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
        eprintln!("[agent {i}: {:?}, first word after {first:.2} s, done after {:.2} s, {} tokens, answer {sum:016x}]", ends[i], done[i], counts[i]);
        assert_ne!(ends[i], End::Full);
    }
    let tokens: usize = counts.iter().sum();
    eprintln!("[{n} agents: {tokens} tokens in {total:.2} s, {:.1} tokens/s in all]", tokens as f32 / total);
}
