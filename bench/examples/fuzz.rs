//! Damaged and hostile input for everything in IronMind that reads bytes it did not
//! make: programs, WebAssembly, model files, disks, team traffic, shell lines.
//!   fuzz [seconds, default 20] [seed, default 1] [model.gguf]
//! Each target has a thread of its own. A panic, or a forged team message that is
//! believed, ends the run with the target and the case's number, which with the seed
//! makes the same input again. Build with overflow checks to find those too:
//!   CARGO_PROFILE_RELEASE_OVERFLOW_CHECKS=true cargo run --release -p bench --example fuzz
//! shortcut: random changes without coverage feedback, which find shallow bugs; use
//! cargo-fuzz for the deep ones.

use std::cell::{Cell, RefCell};
use std::sync::mpsc;
use std::time::{Duration, Instant};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    /// A few changes, of the kinds that break parsers, within the first `reach` bytes.
    fn damage(&mut self, data: &mut Vec<u8>, reach: usize) {
        const EDGES: [u32; 8] = [0, 1, 0x7F, 0xFF, 0x7FFF_FFFF, 0x8000_0000, 0xFFFF_FFFF, 0xFFFF_FFF0];
        for _ in 0..1 + self.below(6) {
            let at = self.below(data.len().min(reach));
            match self.below(6) {
                0 if data.len() > 4 => data[at] ^= 1 << self.below(8),
                1 if at + 4 <= data.len() => data[at..at + 4].copy_from_slice(&EDGES[self.below(8)].to_le_bytes()),
                2 if at + 8 <= data.len() => {
                    let v = self.next() >> self.below(64);
                    data[at..at + 8].copy_from_slice(&v.to_le_bytes());
                }
                3 => data.truncate(at + 1),
                4 if at + 16 < data.len() => {
                    let from = self.below(data.len() - 16);
                    data.copy_within(from..from + 16, at);
                }
                _ => data[at] = self.next() as u8,
            }
        }
    }
}

thread_local!(static CASE: Cell<(&'static str, u64)> = const { Cell::new(("", 0)) });

/// Run `one` with a generator of its own per case until time is up.
fn target(name: &'static str, seed: u64, until: Instant, mut one: impl FnMut(&mut Rng)) {
    let mut n = 0u64;
    while Instant::now() < until {
        CASE.set((name, n));
        one(&mut Rng((seed << 32 ^ n).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1));
        n += 1;
    }
    println!("ok   {name}: {n} cases");
}

fn programs(rng: &mut Rng, seeds: &[Vec<u8>]) {
    let mut file = seeds[rng.below(seeds.len())].clone();
    rng.damage(&mut file, 4096);
    let Ok(image) = pe::parse(&file) else { return };
    if image.size > 16 << 20 {
        return;
    }
    let mut mem = vec![0u8; image.size];
    assert!(image.parts().all(|p| !(p.write && p.execute)), "a part that can be written and run");
    if image.load(&file, &mut mem, |_, f| (f.len() % 9 != 0).then_some(0x1000)).is_ok() {
        let _ = image.exports(&mem);
        let _ = image.tls(&mem, mem.as_ptr() as u64);
    }
}

struct Quiet;
impl wasm::Host for Quiet {
    fn write(&mut self, _: u32, _: &[u8]) {}
    fn now(&self) -> u64 {
        1
    }
    fn random(&mut self, buf: &mut [u8]) {
        buf.fill(4)
    }
}

struct Bytes(Vec<u8>, usize);
impl llm::Source for Bytes {
    fn size(&self) -> u64 {
        self.0.len() as u64
    }
    fn read(&mut self, buf: &mut [u8]) -> Result<(), &'static str> {
        let part = self.0.get(self.1..self.1 + buf.len()).ok_or("the end")?;
        buf.copy_from_slice(part);
        self.1 += buf.len();
        Ok(())
    }
}

/// A model header made from nothing: right at the start, then more and more wrong.
fn header(rng: &mut Rng) -> Vec<u8> {
    let mut b = b"GGUF".to_vec();
    b.extend(3u32.to_le_bytes());
    b.extend((rng.below(4) as u64).to_le_bytes());
    let keys = ["general.architecture", "qwen2.block_count", "qwen2.embedding_length", "tokenizer.ggml.tokens", "qwen2.attention.head_count", "x"];
    b.extend((keys.len() as u64).to_le_bytes());
    for k in keys {
        b.extend((k.len() as u64).to_le_bytes());
        b.extend(k.as_bytes());
        let kind = rng.below(14) as u32;
        b.extend(kind.to_le_bytes());
        match kind {
            8 => {
                b.extend(5u64.to_le_bytes());
                b.extend(b"qwen2");
            }
            9 => {
                b.extend((rng.below(14) as u32).to_le_bytes());
                b.extend((rng.next() >> rng.below(64)).to_le_bytes());
            }
            _ => b.extend(&rng.next().to_le_bytes()[..[1, 1, 2, 2, 4, 4, 4, 1, 0, 0, 8, 8, 8, 4][kind as usize]]),
        }
    }
    b.extend((0..rng.below(300)).map(|_| rng.next() as u8));
    b.resize(b.len() + 4096, 0);
    b
}

const BLOCK: usize = 4096;
#[derive(Clone)]
struct Mem(Vec<u8>);
impl fs::Disk for Mem {
    fn blocks(&self) -> u64 {
        (self.0.len() / BLOCK) as u64
    }
    fn read(&mut self, block: u64, buf: &mut [u8]) -> fs::Result<()> {
        let at = block as usize * BLOCK;
        buf.copy_from_slice(self.0.get(at..at + buf.len()).ok_or(fs::Error::Disk)?);
        Ok(())
    }
    fn write(&mut self, block: u64, buf: &[u8]) -> fs::Result<()> {
        let at = block as usize * BLOCK;
        self.0.get_mut(at..at + buf.len()).ok_or(fs::Error::Disk)?.copy_from_slice(buf);
        Ok(())
    }
    fn flush(&mut self) -> fs::Result<()> {
        Ok(())
    }
}

fn whole_disk() -> Mem {
    let Ok(mut f) = fs::Fs::format(Mem(vec![0; 1 << 20])) else { panic!("no disk") };
    for i in 0..20 {
        f.make_dir(&format!("/d{i}")).unwrap();
        f.write(&format!("/d{i}/f"), &vec![i as u8; 700 * i]).unwrap();
    }
    f.into_disk()
}

fn disks(rng: &mut Rng, whole: &Mem) {
    let mut disk = whole.clone();
    let len = disk.0.len();
    rng.damage(&mut disk.0, 64 << 10);
    disk.0.resize(len, 0);
    let Ok(mut f) = fs::Fs::mount(disk) else { return };
    for e in f.list("/").unwrap_or_default() {
        let path = format!("/{}/f", e.name);
        if let Ok(size) = f.size(&path) {
            let mut buf = vec![0; (size as usize).min(1 << 20)];
            let _ = f.read(&path, &mut buf);
        }
    }
    let _ = f.write("/new", b"still works");
}

fn traffic(rng: &mut Rng, key: &team::Key, real: &[u8]) {
    let mut members = team::Members::new();
    let mut b = real.to_vec();
    rng.damage(&mut b, usize::MAX);
    if b != real {
        members.hear(key, [9; 6], &b, [10, 0, 0, 1], 1);
        assert!(members.all().is_empty(), "believed a forged greeting");
    }
    let (called, caller) = ([1; 32], [2; 32]);
    let wire = |mine, theirs, i_called| team::Wire::new(key, mine, &seal::public(theirs), i_called).unwrap();
    let mut sealed = Vec::new();
    wire(&caller, &called, true).seal(team::Kind::Run, b"shutdown", &mut sealed);
    let before = sealed.clone();
    rng.damage(&mut sealed, usize::MAX);
    let changed = !sealed.starts_with(&before);
    let opened = wire(&called, &caller, false).open(&mut sealed);
    assert!(!(changed && matches!(opened, Ok(Some(_)))), "believed a forged command");
}

/// A system where little works, and that interrupts after a while.
#[derive(Default)]
struct Nothing(RefCell<u32>);
impl sh::Os for Nothing {
    fn list(&mut self, _: &str) -> Result<Vec<sh::Item>, String> {
        Ok(Vec::new())
    }
    fn info(&mut self, _: &str) -> Result<sh::Item, String> {
        Err("no such file".into())
    }
    fn read(&mut self, _: &str, _: usize) -> Result<Vec<u8>, String> {
        Ok(b"some words 12\nmore (words) 7\n".to_vec())
    }
    fn write(&mut self, _: &str, _: &[u8]) -> Result<(), String> {
        Ok(())
    }
    fn make_dir(&mut self, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn remove(&mut self, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn rename(&mut self, _: &str, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn usage(&mut self) -> Result<(u64, u64), String> {
        Ok((1, 2))
    }
    fn time(&mut self) -> u64 {
        1_700_000_000
    }
    fn micros(&mut self) -> u64 {
        1
    }
    fn sleep(&mut self, _: u64) {}
    fn interrupted(&mut self) -> bool {
        *self.0.borrow_mut() += 1;
        *self.0.borrow() > 2000
    }
    fn put(&mut self, _: &[u8]) {}
    fn facts(&mut self) -> sh::Facts {
        sh::Facts::default()
    }
    fn system(&mut self, _: &[String]) -> Option<Result<String, String>> {
        None
    }
}

fn lines(rng: &mut Rng) {
    const WORDS: [&str; 44] = [
        "echo", "for", "i", "in", "do", "done", "if", "then", "fi", "while", "$(", ")", "$((", "))", "'", "\"", "`", "|", ";", "&&", "||", ">", ">>",
        "<", "$i", "${i", "}", "seq", "3", "grep", "-e", "[a-", "sed", "s/a/b/", "sort", "awk", "find", "/", "*", "?", "\\", "99999999999999999999", "-1", "é",
    ];
    let line: Vec<&str> = (0..1 + rng.below(14)).map(|_| WORDS[rng.below(WORDS.len())]).collect();
    let mut bytes = line.join(if rng.below(3) == 0 { "" } else { " " }).into_bytes();
    if rng.below(2) == 0 {
        rng.damage(&mut bytes, usize::MAX);
    }
    let mut shell = sh::Shell::new(false);
    let mut os = Nothing::default();
    shell.line(&String::from_utf8_lossy(&bytes), &mut os);
    shell.line("done", &mut os);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let number = |i: usize, or: u64| args.get(i).and_then(|a| a.parse().ok()).unwrap_or(or);
    let (seconds, seed) = (number(0, 20), number(1, 1));
    std::panic::set_hook(Box::new(|info| {
        let (name, n) = CASE.get();
        eprintln!("FAIL {name}, case {n}: {info}");
        std::process::exit(1);
    }));
    let until = Instant::now() + Duration::from_secs(seconds);
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
    let read = |p: &str| std::fs::read(format!("{root}/{p}")).unwrap_or_else(|e| panic!("{p}: {e}"));
    let exes: Vec<_> = ["hello", "crt-md", "winapi", "spin", "ucrt"].map(|n| read(&format!("pe/apps/{n}.exe"))).into_iter().chain([pe::hello("hi")]).collect();
    let apps = ["hello", "bomb", "deep"].map(|n| read(&format!("wasm/apps/{n}.wasm")));
    let model = args.get(2).map(|p| std::fs::read(p).unwrap_or_else(|e| panic!("{p}: {e}"))).map(|mut m| {
        m.truncate(12 << 20);
        m
    });
    std::thread::scope(|s| {
        s.spawn(move || target("programs (.exe)", seed, until, |r| programs(r, &exes)));
        s.spawn(move || {
            let mut endless = 0;
            target("WebAssembly", seed, until, |r| {
                let mut app = apps[r.below(3)].clone();
                r.damage(&mut app, usize::MAX);
                let (tell, told) = mpsc::channel();
                let case = CASE.get();
                // One that never ends is right to: the system stops those by their time.
                std::thread::Builder::new().stack_size(8 << 20).spawn(move || {
                    CASE.set(case);
                    let _ = wasm::run(&app, &["app"], 1 << 20, Box::new(Quiet));
                    let _ = tell.send(());
                }).unwrap();
                if told.recv_timeout(Duration::from_secs(2)).is_err() {
                    endless += 1;
                    assert!(endless < 50, "too many endless apps to go on");
                }
            });
        });
        s.spawn(move || {
            target("model files", seed, until, |r| {
                let bytes = match &model {
                    Some(m) if r.below(64) == 0 => {
                        let mut m = m.clone();
                        r.damage(&mut m, 8192);
                        m
                    }
                    _ => {
                        let mut b = header(r);
                        if r.below(2) == 0 {
                            r.damage(&mut b, usize::MAX);
                        }
                        b
                    }
                };
                let _ = llm::memory_needed(&mut Bytes(bytes.clone(), 0), 2048);
                if bytes.len() < 1 << 20 {
                    let _ = llm::Chat::load(&mut Bytes(bytes, 0), 64, llm::Settings::new(1), |_| {});
                }
            })
        });
        s.spawn(move || {
            let whole = whole_disk();
            target("disks", seed, until, |r| disks(r, &whole))
        });
        s.spawn(move || {
            let key = team::Key::new("a key that nobody knows").unwrap();
            let real = team::greeting(&key, [1; 6], 7, 1, &team::Status { name: "one".into(), cores: 4, ..Default::default() });
            target("team traffic", seed, until, |r| traffic(r, &key, &real))
        });
        s.spawn(move || target("shell lines", seed, until, lines));
    });
}
