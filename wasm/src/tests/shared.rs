//! Files through `Files` as the calls use them, and the manifest.

use super::*;
use crate::files::{Files, How};
use std::collections::BTreeMap;

/// Files in memory: None is a folder.
#[derive(Default)]
struct Disk(BTreeMap<String, Option<Vec<u8>>>);

impl Host for Disk {
    fn write(&mut self, _: u32, _: &[u8]) {}
    fn now(&self) -> u64 {
        0
    }
    fn random(&mut self, _: &mut [u8]) {}
    fn stat(&mut self, path: &str) -> Result<Item, Fault> {
        let path = path.trim_end_matches('/');
        let f = self.0.get(path).ok_or(Fault::NotFound)?;
        Ok(Item { name: path.into(), dir: f.is_none(), size: f.as_ref().map_or(0, |d| d.len() as u64) })
    }
    fn read(&mut self, path: &str, _: usize) -> Result<Vec<u8>, Fault> {
        self.0.get(path).cloned().flatten().ok_or(Fault::NotFound)
    }
    fn save(&mut self, path: &str, data: &[u8]) -> Result<(), Fault> {
        self.0.insert(path.into(), Some(data.into()));
        Ok(())
    }
}

const NEW: How = How { create: true, folder: false, new: false, empty: true, append: false, reads: true, writes: true };
const READ: How = How { create: false, folder: false, new: false, empty: false, append: false, reads: true, writes: false };

#[test]
fn an_app_reads_and_writes_its_folder() {
    let mut disk = Disk::default();
    disk.0.insert("/home/a/notes".into(), None);
    let mut f = Files::new(vec![("/notes".into(), "/home/a/notes".into())], 100);
    assert_eq!(f.shared(3), Ok("/notes"));
    let fd = f.open(&mut disk, 3, b"x.txt", NEW).unwrap();
    assert_eq!(f.write(fd, b"hello", None), Ok(5));
    assert_eq!(f.seek(fd, -3, 2), Ok(2));
    f.write(fd, b"LL", None).unwrap();
    let mut buf = [0; 9];
    assert_eq!((f.read(fd, &mut buf, Some(0)), &buf[..5]), (Ok(5), &b"heLLo"[..]));
    assert_eq!(disk.0["/home/a/notes/x.txt"], Some(vec![]), "made at once, written when closed");
    f.close(&mut disk, fd).unwrap();
    assert_eq!(disk.0["/home/a/notes/x.txt"], Some(b"heLLo".to_vec()));
    // Only as open as it asked, and only as much as there is room for.
    let fd = f.open(&mut disk, 3, b"./a/../x.txt", READ).unwrap();
    assert_eq!(f.write(fd, b"no", None), Err(Fault::NotOpen));
    let big = f.open(&mut disk, 3, b"big", NEW).unwrap();
    assert_eq!(f.write(big, &[1; 96], None), Err(Fault::Full), "5 of 100 are in use");
    assert_eq!(f.write(big, &[1; 1], Some(u64::MAX - 1)), Err(Fault::Full));
    assert_eq!(f.resize(big, 95), Ok(()));
    f.close(&mut disk, big).unwrap();
    assert_eq!(f.resize(fd, 0), Err(Fault::Invalid));
    // What is still open is written when the app ends.
    let last = f.open(&mut disk, 3, b"last", NEW).unwrap();
    f.write(last, b"kept", None).unwrap();
    f.end(&mut disk).unwrap();
    assert_eq!(disk.0["/home/a/notes/last"], Some(b"kept".to_vec()));
}

#[test]
fn no_path_leads_out_of_a_folder() {
    let mut disk = Disk::default();
    disk.0.insert("/home/a/secret".into(), Some(b"key".to_vec()));
    disk.0.insert("/home/a/notes".into(), None);
    let mut f = Files::new(vec![("/notes".into(), "/home/a/notes".into())], 100);
    for out in [&b"../secret"[..], b"/home/a/secret", b"a/../../secret", b"..", b"a/b/../../../notes/../secret"] {
        assert_eq!(f.open(&mut disk, 3, out, READ), Err(Fault::Outside), "{}", String::from_utf8_lossy(out));
    }
    assert_eq!(f.open(&mut disk, 3, b"a\0b", READ), Err(Fault::Invalid));
    assert_eq!(f.open(&mut disk, 3, &[0xFF], READ), Err(Fault::Invalid));
    for fd in [-1, 0, 2, 4, i32::MIN, i32::MAX] {
        assert_eq!(f.open(&mut disk, fd, b"x", READ), Err(Fault::NotOpen));
        assert!(f.close(&mut disk, fd).is_err() && f.shared(fd).is_err());
    }
    assert_eq!(f.close(&mut disk, 3), Err(Fault::Denied), "or its number would go to a file");
}

#[test]
fn a_file_through_real_calls() {
    // path_open(3, 0, 64, 5, create, all rights, all, 0, 0), then fd_write to it, then exit.
    let mut data = b"a.txt\0\0\0".to_vec();
    data.extend(64u32.to_le_bytes());
    data.extend(5u32.to_le_bytes());
    let mut body = Vec::new();
    [3, 0, 64, 5, 1].iter().for_each(|&a| i32_const(a, &mut body));
    for _ in 0..2 {
        body.extend([0x42, 0x7F]); // i64.const -1
    }
    [0, 0].iter().for_each(|&a| i32_const(a, &mut body));
    body.extend([0x10, 0, 0x1A]);
    i32_const(0, &mut body);
    body.extend([0x28, 2, 0]); // the number it got
    [72, 1, 8].iter().for_each(|&a| i32_const(a, &mut body));
    body.extend([0x10, 1, 0x10, 2]);
    let mut wasm = app(&[("path_open", 9, 1), WRITE, EXIT], &data, &body);
    // Rights are 64 bits: patch the type of path_open.
    let at = wasm.windows(11).position(|w| w == [0x60, 9, 0x7F, 0x7F, 0x7F, 0x7F, 0x7F, 0x7F, 0x7F, 0x7F, 0x7F]).unwrap();
    wasm[at + 7] = 0x7E;
    wasm[at + 8] = 0x7E;

    struct Shared(Rc<RefCell<Disk>>);
    impl Host for Shared {
        fn write(&mut self, _: u32, _: &[u8]) {}
        fn now(&self) -> u64 {
            0
        }
        fn random(&mut self, _: &mut [u8]) {}
        fn folders(&self) -> Vec<(String, String)> {
            vec![(".".into(), "/data".into())]
        }
        fn stat(&mut self, path: &str) -> Result<Item, Fault> {
            self.0.borrow_mut().stat(path)
        }
        fn save(&mut self, path: &str, data: &[u8]) -> Result<(), Fault> {
            self.0.borrow_mut().save(path, data)
        }
    }
    let disk = Rc::new(RefCell::new(Disk::default()));
    assert_eq!(run(&wasm, &["app"], 1 << 20, Box::new(Shared(disk.clone()))), Ok(0));
    assert_eq!(disk.borrow().0["/data/a.txt"], Some(b"a.txt".to_vec()));
}

const NOTES: &str = r#"
name = "notes"          # a comment
version = "1.2.0"
run = "notes.wasm"
memory = "16M"

[can]
window = true
files = ["~/notes", "/tmp"]
network = ["api.example.org:443"]
model = true

[why]
network = "Copies your notes to your own server"
"#;

#[test]
fn a_manifest_says_what_an_app_wants() {
    let m = Manifest::parse(NOTES).unwrap();
    assert_eq!((m.name.as_str(), m.version.as_str(), m.run.as_str(), m.memory), ("notes", "1.2.0", "notes.wasm", 16 << 20));
    let wants: Vec<_> = m.wants.iter().map(|(r, on)| (*r, on.as_str())).collect();
    assert_eq!(wants, [(Right::Files, "~/notes"), (Right::Files, "/tmp"), (Right::Network, "api.example.org:443"), (Right::Model, "")]);
    assert_eq!((m.reason(Right::Network), m.reason(Right::Model)), ("Copies your notes to your own server", ""));
}

#[test]
fn what_a_manifest_says_must_be_understood() {
    let with = |line: &str| Manifest::parse(&NOTES.replace("model = true", line));
    for bad in [
        "camera = true", "model = \"yes\"", "files = [\"notes\"]", "files = [\"~/../b\"]", "files = [\"/a/../b\"]", "network = [\"host\"]",
        "network = [\"host:99999\"]", "files = [\"~\"", "model = true true", "[everything]", "model", "files = \"~\"", "window = [\"x\"]",
    ] {
        assert!(with(bad).is_err(), "{bad}");
    }
    assert!(Manifest::parse(&NOTES.replace("notes.wasm", "../sh.wasm")).is_err());
    assert!(Manifest::parse(&NOTES.replace("\"1.2.0\"", "\"1/2\"")).is_err());
    assert!(Manifest::parse("name = \"x\"").unwrap_err().contains("version"));
}
