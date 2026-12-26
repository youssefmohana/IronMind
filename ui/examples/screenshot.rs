//! Renders the desktop on the host with a real training run and the real shell over
//! files in memory, and saves a PPM image.
//! Usage: cargo run -p ui --example screenshot -- out.ppm [step ...]
//! A step is `x,y` for a click there, `type:text` to type text and press Enter,
//! `key:name` for a key such as tab, up or ctrl+c, `note:text` for a system
//! message, `team:n` for a team of n machines, or `chat` for a conversation.

use std::collections::BTreeMap;
use std::io::Write;
use ui::{AgentRow, Chat, ChatState, Desktop, Event, FileRow, JobRow, Key, Score, Scores, ShellState, Stats, System, Training};

/// System messages waiting for the desktop, from `note:` steps.
static MESSAGES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
/// How many machines the team has, from a `team:` step.
static TEAM: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Files in memory. Folders are `None`.
struct Disk {
    files: BTreeMap<String, Option<Vec<u8>>>,
    out: Vec<u8>,
    open: Option<String>,
}

impl Disk {
    fn items(&self, path: &str) -> Result<Vec<sh::Item>, String> {
        if path != "/" && self.files.get(path) != Some(&None) {
            return Err("no such file or folder".into());
        }
        let start = if path == "/" { "/".to_string() } else { format!("{path}/") };
        Ok(self
            .files
            .iter()
            .filter_map(|(p, f)| {
                let name = p.strip_prefix(&start).filter(|n| !n.contains('/'))?;
                Some(sh::Item { name: name.into(), dir: f.is_none(), size: f.as_ref().map_or(0, |d| d.len() as u64), ..Default::default() })
            })
            .collect())
    }
}

impl sh::Os for Disk {
    fn list(&mut self, path: &str) -> Result<Vec<sh::Item>, String> {
        self.items(path)
    }
    fn info(&mut self, path: &str) -> Result<sh::Item, String> {
        if path == "/" {
            return Ok(sh::Item { name: "/".into(), dir: true, ..Default::default() });
        }
        let f = self.files.get(path).ok_or("no such file or folder")?;
        let name = path.rsplit('/').next().unwrap_or("").into();
        Ok(sh::Item { name, dir: f.is_none(), size: f.as_ref().map_or(0, |d| d.len() as u64), ..Default::default() })
    }
    fn read(&mut self, path: &str, limit: usize) -> Result<Vec<u8>, String> {
        let data = self.files.get(path).ok_or("no such file or folder")?.clone().ok_or("that is a folder")?;
        if data.len() > limit { Err("the file is too large for this".into()) } else { Ok(data) }
    }
    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), String> {
        self.files.insert(path.into(), Some(data.into()));
        Ok(())
    }
    fn make_dir(&mut self, path: &str) -> Result<(), String> {
        self.files.insert(path.into(), None);
        Ok(())
    }
    fn remove(&mut self, path: &str) -> Result<(), String> {
        self.files.remove(path).map(|_| ()).ok_or("no such file or folder".into())
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
        let f = self.files.remove(from).ok_or("no such file or folder")?;
        self.files.insert(to.into(), f);
        Ok(())
    }
    fn usage(&mut self) -> Result<(u64, u64), String> {
        Ok((812 << 20, 4 << 30))
    }
    fn time(&mut self) -> u64 {
        ui::seconds(2026, 12, 16, 16 * 3600 + 20 * 60 + 37)
    }
    fn micros(&mut self) -> u64 {
        754_000_000
    }
    fn sleep(&mut self, _: u64) {}
    fn interrupted(&mut self) -> bool {
        false
    }
    fn put(&mut self, bytes: &[u8]) {
        self.out.extend_from_slice(bytes);
    }
    fn facts(&mut self) -> sh::Facts {
        sh::Facts {
            cpu: host_cpu("model name").unwrap_or_else(|| "this computer".into()),
            mhz: host_cpu("cpu MHz").and_then(|m| m.split('.').next()?.parse().ok()).unwrap_or(0),
            cores: 8,
            vectors: "AVX2",
            pool_used: 24 << 20,
            pool_size: 900 << 20,
            kernel_used: 13 << 20,
            kernel_size: 44 << 20,
            jobs: 2,
            load: 37,
        }
    }
    fn system(&mut self, args: &[String]) -> Option<Result<String, String>> {
        match args[0].as_str() {
            "ps" => Some(Ok("  ID  JOB    STATE    PRIO        PEAK/BUDGET       CPU  RESULT\n   1  train  done     normal     196K/  8192K   2.31s  accuracy 97%\n   4  spin   running  normal       0K/ 16384K  15.20s\n".into())),
            "open" | "edit" => {
                self.open = Some(format!("{}:{}", if args[0] == "open" { "app" } else { "edit" }, args.get(1).map_or("", |a| a)));
                Some(Ok(String::new()))
            }
            _ => Some(Err("not in the host preview".into())),
        }
    }
}

struct Host {
    training: Training,
    scores: Scores,
    chat: Box<Chat>,
    ticks: std::cell::Cell<u64>,
    shell: sh::Shell,
    disk: Disk,
}

impl System for Host {
    fn shell_send(&mut self, line: &str, width: usize) -> Result<(), String> {
        self.shell.width = width;
        self.shell.line(line, &mut self.disk);
        Ok(())
    }
    fn shell_news(&self) -> bool {
        true
    }
    fn shell_take(&mut self, into: &mut Vec<u8>) -> ShellState {
        into.append(&mut self.disk.out);
        let folder = self.shell.folder().into();
        ShellState { running: false, more: self.shell.unfinished(), exit: false, folder, open: self.disk.open.take(), ..Default::default() }
    }
    fn shell_interrupt(&mut self) {
        self.shell.cancel();
    }
    fn new_messages(&mut self) -> Vec<String> {
        std::mem::take(&mut *MESSAGES.lock().unwrap())
    }
    fn jobs(&self) -> Vec<JobRow> {
        let row = |id, name, state, peak: usize, budget: usize, cpu_ms| JobRow {
            id, name, state, priority: "normal", budget: budget << 20, peak: peak << 10, cpu_ms,
            active: state == "running" || state == "queued",
            said: String::new(),
        };
        vec![
            row(1, "train", "done", 196, 8, 2310),
            row(2, "bench", "done", 772, 16, 520),
            row(3, "hog", "failed", 11300, 12, 40),
            row(4, "spin", "running", 0, 16, 15200),
            row(5, "train", "running", 196, 8, 1240),
        ]
    }
    fn team(&self) -> Vec<AgentRow> {
        let row = |i: usize| AgentRow {
            name: format!("iron-4d{:02}", i + 1),
            cores: 8,
            load: (37 * i * i % 101) as u8,
            busy: i % 3 == 1,
            thinks: i % 4 == 0,
        };
        (0..TEAM.load(std::sync::atomic::Ordering::Relaxed)).map(row).collect()
    }
    fn stats(&self) -> Stats {
        let t = self.ticks.get() + 25;
        self.ticks.set(t);
        Stats {
            ticks: t,
            idle_ticks: t / 3 + (t / 25 * 7 % 11),
            pool_used: 24 << 20,
            pool_size: 900 << 20,
            kernel_used: 13 << 20,
            kernel_size: 44 << 20,
            uptime_ms: 754_000,
            time: ui::seconds(2026, 12, 16, 16 * 3600 + 20 * 60 + 37),
        }
    }
    fn training(&self, into: &mut Training) {
        *into = self.training.clone();
    }
    fn scores(&self) -> Scores {
        self.scores
    }
    fn cpu_name(&self) -> String {
        "Host preview".into()
    }
    fn sound_card(&self) -> Option<&'static str> {
        Some("AC97 sound card")
    }
    fn play(&mut self, fill: &mut dyn FnMut(u32, &mut [i16])) -> usize {
        fill(22050, &mut [0; 2205]);
        0
    }
    fn silence(&mut self) {}
    fn chat(&self, into: &mut Chat) -> String {
        into.clone_from(&self.chat);
        String::new()
    }
    fn chat_load(&mut self, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn chat_ask(&mut self, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn chat_stop(&mut self) {}
    fn chat_forget(&mut self) {}
    fn disk_usage(&self) -> Option<(u64, u64)> {
        Some((812 << 20, 4 << 30))
    }
    fn list(&self, path: &str) -> Result<Vec<FileRow>, String> {
        let items = self.disk.items(path)?;
        Ok(items.into_iter().map(|i| FileRow { name: i.name, dir: i.dir, size: i.size }).collect())
    }
    fn read(&self, path: &str, _: usize) -> Result<Vec<u8>, String> {
        self.disk.files.get(path).cloned().flatten().ok_or("no such file".into())
    }
    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), String> {
        sh::Os::write(&mut self.disk, path, data)
    }
    fn make_dir(&mut self, path: &str) -> Result<(), String> {
        sh::Os::make_dir(&mut self.disk, path)
    }
    fn remove(&mut self, path: &str) -> Result<(), String> {
        sh::Os::remove(&mut self.disk, path)
    }
}

fn disk() -> Disk {
    let mut files = BTreeMap::new();
    let notes = "# Experiments\nlr=0.01 accuracy=0.97 loss=0.081\nlr=0.03 accuracy=0.95 loss=0.122\nlr=0.10 accuracy=0.71 loss=0.540\n";
    let train = "#!/bin/sh\n# Train three times and keep the best.\nfor i in 1 2 3; do\n    run train --prio high\ndone\n";
    for (path, data) in [
        ("/models", None),
        ("/models/circle.rnn", Some(vec![7; 1200])),
        ("/models/qwen2.5-coder-0.5b.gguf", Some(vec![0; 3_978_080])),
        ("/projects", None),
        ("/projects/vision", None),
        ("/projects/vision/notes.md", Some(notes.as_bytes().to_vec())),
        ("/projects/vision/train.sh", Some(train.as_bytes().to_vec())),
        ("/projects/vision/data.csv", Some((0..400).map(|i| format!("{i},{}\n", i * 7 % 13)).collect::<String>().into_bytes())),
        ("/readme.txt", Some(b"Welcome to IronMind.\n".to_vec())),
    ] {
        files.insert(path.to_string(), data);
    }
    Disk { files, out: Vec::new(), open: None }
}

/// A line of /proc/cpuinfo, so that pictures show the computer they were made on.
fn host_cpu(key: &str) -> Option<String> {
    let info = std::fs::read_to_string("/proc/cpuinfo").ok()?;
    let line = info.lines().find(|l| l.starts_with(key))?;
    Some(line.split_once(':')?.1.trim().to_string())
}

fn main() {
    let path = std::env::args().nth(1).expect("output path");
    let mut training = Training::EMPTY;
    ai::simd::detect();
    ai::nn::train_circle(1000, |p| {
        training.job = 5;
        training.step = p.step as u32;
        training.steps = 1000;
        training.correct = p.correct as u32;
        training.loss[training.loss_len] = (p.loss * 1000.0) as u32;
        training.loss_len += 1;
        p.paint(&mut training.grid, &mut training.points);
    });
    let mode = std::env::args().nth(2);
    // The real benchmark on this host, on one core, for the Benchmark window.
    let mut scores = Scores { job: 7, ..Scores::EMPTY };
    if mode.as_deref() == Some("bench") {
        let start = std::time::Instant::now();
        bench::run(256, 64 << 20, &|| start.elapsed().as_micros() as u64, |s| {
            let security = s.area == bench::Area::Security;
            scores.push(Score { security, name: s.name, unit: s.unit, milli: s.milli });
        });
    }
    let mut chat = Box::new(Chat::EMPTY);
    if mode.as_deref() == Some("chat") {
        (chat.job, chat.state, chat.tokens, chat.limit, chat.speed) = (6, ChatState::Writing, 318, 2048, 94);
        chat.set_model("qwen2.5-coder-0.5b.gguf");
        for (kind, text) in [
            (Chat::QUESTION, "What is the capital of France?"),
            (Chat::ANSWER, "The capital of France is Paris."),
            (Chat::QUESTION, "Write a Rust function that adds two numbers, and explain in one or two sentences how it works and when to use it."),
            (Chat::ANSWER, "Certainly! Below is a simple Rust function that adds two numbers:\n\n```rust\nfn add_two_numbers(a: i32, b: i32) -> i32 {\n    a + b\n}\n```\n\nThe function `add_two_numbers` takes two parameters, `a` and `b`, both of type `i32`, and returns their sum. Use it wherever"),
        ] {
            chat.begin(kind);
            chat.push(text.as_bytes());
        }
    }
    // SIZE=1920x1080 for another screen.
    let size = std::env::var("SIZE").unwrap_or_else(|_| "1280x800".into());
    let (w, h) = size.split_once('x').map(|(w, h)| (w.parse().expect("width"), h.parse().expect("height"))).expect("SIZE as WxH");
    let host = Host { training, scores, chat, ticks: 0.into(), shell: sh::Shell::new(true), disk: disk() };
    let start = std::time::Instant::now();
    let mut d = Desktop::new(w as i32, h as i32, host);
    let mut screen = vec![0u32; w * h];
    d.frame(|x, y, row| screen[y * w + x..][..row.len()].copy_from_slice(row));
    let first = start.elapsed();
    let start = std::time::Instant::now();
    for _ in 0..100 {
        d.refresh();
        d.frame(|x, y, row| screen[y * w + x..][..row.len()].copy_from_slice(row));
    }
    // To stderr, so that the image on stdout-free runs stays the only output.
    eprintln!("wallpaper and first frame {:.1} ms, a live update {:.2} ms", first.as_secs_f64() * 1e3, start.elapsed().as_secs_f64() * 10.0);
    for step in std::env::args().skip(2) {
        let mut keys = Vec::new();
        if let Some(text) = step.strip_prefix("type:") {
            keys.extend(text.chars().map(Key::Char));
            keys.push(Key::Enter);
        } else if let Some(name) = step.strip_prefix("key:") {
            keys.push(match name {
                "tab" => Key::Tab,
                "up" => Key::Up,
                "enter" => Key::Enter,
                "left" => Key::Left,
                "pageup" => Key::PageUp,
                "menu" => Key::Menu,
                "layout" => Key::Layout,
                n if n.starts_with("ctrl+") => Key::Ctrl(n.as_bytes()[5]),
                n => n.chars().map(Key::Char).next().expect("a key"),
            });
        } else if let Some(text) = step.strip_prefix("note:") {
            // A system message, such as "[job 5] done hello.exe exited with 0".
            MESSAGES.lock().unwrap().push(text.into());
            d.refresh();
        } else if let Some(n) = step.strip_prefix("team:") {
            TEAM.store(n.parse().expect("team:n"), std::sync::atomic::Ordering::Relaxed);
            d.refresh();
        } else if step == "lang:ar" {
            ui::arabic::set(true);
        } else if let Some(text) = step.strip_prefix("text:") {
            keys.extend(text.chars().map(Key::Char));
        }
        for k in keys {
            d.event(Event::Key(k));
            d.frame(|x, y, row| screen[y * w + x..][..row.len()].copy_from_slice(row));
        }
        let Some((x, y)) = step.split_once(',').filter(|_| step.as_bytes()[0].is_ascii_digit()) else { continue };
        let at = |v: &str, size: usize| (v.parse::<usize>().unwrap() * 65535 / (size - 1)) as u16;
        for left in [false, true, false] {
            d.event(Event::MouseAt { x: at(x, w), y: at(y, h), left });
            d.frame(|x, y, row| screen[y * w + x..][..row.len()].copy_from_slice(row));
        }
    }
    for _ in 0..70 {
        d.refresh();
    }
    d.frame(|x, y, row| screen[y * w + x..][..row.len()].copy_from_slice(row));
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    for p in screen {
        out.extend([(p >> 16) as u8, (p >> 8) as u8, p as u8]);
    }
    std::fs::File::create(path).unwrap().write_all(&out).unwrap();
}
