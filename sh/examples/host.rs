//! Run the shell of RustOS on this computer, for tests and to measure it.
//! The folder in the first argument appears as `/`:
//! `cargo run --release -p sh --example host <folder> ['command ...']`

use sh::{Facts, Item, Os, Shell};
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

struct Host {
    root: PathBuf,
    start: Instant,
}

impl Host {
    fn at(&self, path: &str) -> PathBuf {
        self.root.join(path.trim_start_matches('/'))
    }
}

fn plain(e: std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::NotFound => "no such file or folder".into(),
        _ => e.to_string(),
    }
}

impl Os for Host {
    fn list(&mut self, path: &str) -> Result<Vec<Item>, String> {
        let mut out = Vec::new();
        for e in std::fs::read_dir(self.at(path)).map_err(plain)? {
            let e = e.map_err(plain)?;
            let m = e.metadata().map_err(plain)?;
            out.push(Item { name: e.file_name().to_string_lossy().into(), dir: m.is_dir(), size: m.len(), ..Default::default() });
        }
        Ok(out)
    }
    fn info(&mut self, path: &str) -> Result<Item, String> {
        let m = std::fs::metadata(self.at(path)).map_err(plain)?;
        Ok(Item { name: path.rsplit('/').next().unwrap_or("/").into(), dir: m.is_dir(), size: m.len(), ..Default::default() })
    }
    fn read(&mut self, path: &str, limit: usize) -> Result<Vec<u8>, String> {
        let data = std::fs::read(self.at(path)).map_err(plain)?;
        if data.len() > limit { Err("the file is too large for this".into()) } else { Ok(data) }
    }
    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), String> {
        std::fs::write(self.at(path), data).map_err(plain)
    }
    fn make_dir(&mut self, path: &str) -> Result<(), String> {
        std::fs::create_dir(self.at(path)).map_err(plain)
    }
    fn remove(&mut self, path: &str) -> Result<(), String> {
        let at = self.at(path);
        if at.is_dir() { std::fs::remove_dir(at) } else { std::fs::remove_file(at) }.map_err(plain)
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
        std::fs::rename(self.at(from), self.at(to)).map_err(plain)
    }
    fn usage(&mut self) -> Result<(u64, u64), String> {
        Err("there is no disk here".into())
    }
    fn time(&mut self) -> u64 {
        SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs())
    }
    fn micros(&mut self) -> u64 {
        self.start.elapsed().as_micros() as u64
    }
    fn sleep(&mut self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }
    fn interrupted(&mut self) -> bool {
        false
    }
    fn put(&mut self, bytes: &[u8]) {
        if std::io::stdout().write_all(bytes).is_err() {
            std::process::exit(0);
        }
    }
    fn facts(&mut self) -> Facts {
        Facts { cpu: "this computer".into(), cores: 1, vectors: "unknown", ..Facts::default() }
    }
    fn system(&mut self, _: &[String]) -> Option<Result<String, String>> {
        None
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let root = args.next().expect("give the folder that becomes /").into();
    let mut os = Host { root, start: Instant::now() };
    let mut shell = Shell::new(false);
    if let Some(command) = args.next() {
        shell.line(&command, &mut os);
        return;
    }
    for line in std::io::stdin().lock().lines() {
        if !shell.line(&line.expect("text"), &mut os) {
            break;
        }
    }
}
