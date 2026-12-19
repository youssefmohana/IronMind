//! Try a model on the host.
//!   chat <model.gguf> ask "question" ["follow-up" ...]
//!   chat <model.gguf> inspect "raw text" ...      prints JSON for each text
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
    let mut chat = Chat::load(&mut Disk(BufReader::new(file), size), 2048, settings, |_| {}).expect("load");
    eprintln!("loaded in {:.1} s", start.elapsed().as_secs_f32());
    if let Ok(n) = std::env::var("SHORTLIST") {
        chat.set_shortlist(n.parse().expect("SHORTLIST is a number"));
    }
    chat.set_clock(|| {
        static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        START.get_or_init(Instant::now).elapsed().as_micros() as u64
    });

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
        let speed = count as f32 / (start.elapsed() - first).as_secs_f32();
        println!();
        let drafted = chat.drafted - drafted;
        eprintln!("[{end:?}, first word after {:.2} s, then {speed:.1} tokens/s, {drafted} of {count} drafted]", first.as_secs_f32());
        assert_ne!(end, End::Full);
    }
}
