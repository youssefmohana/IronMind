//! Compared with `gzip`, `tar`, `openssl` and `git` themselves, which Linux has.

use super::*;
use crate::git::*;
use std::process::{Command, Stdio};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) as usize
    }
}

/// Like a text: words that come again and again.
fn text(len: usize, rng: &mut Rng) -> Vec<u8> {
    let mut out = Vec::new();
    while out.len() < len {
        match rng.next() % 8 {
            0 => out.push(rng.next() as u8),
            1 => out.extend(vec![b' '; rng.next() % 300]),
            i => out.extend(["fn main() ", "let x = 5;\n", "شاي ", "the quick ", "return", "{}"][i - 2].as_bytes()),
        }
    }
    out.truncate(len);
    out
}

fn sh(folder: &std::path::Path, line: &str, input: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut child = Command::new("sh").args(["-ec", line]).current_dir(folder).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let input = input.to_vec();
    let writer = std::thread::spawn(move || drop(stdin.write_all(&input)));
    let out = child.wait_with_output().unwrap();
    writer.join().unwrap();
    assert!(out.status.success(), "{line}: {}", String::from_utf8_lossy(&out.stderr));
    out.stdout
}

fn folder(name: &str) -> std::path::PathBuf {
    let f = std::env::temp_dir().join(format!("iron-pack-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&f);
    std::fs::create_dir_all(&f).unwrap();
    f
}

#[test]
fn unpacks_what_gzip_packs_at_every_level() {
    let mut rng = Rng(3);
    let dir = folder("gzip");
    for len in [0, 1, 100, 65_535, 300_000] {
        let data = text(len, &mut rng);
        for level in ["-1", "-6", "-9"] {
            let packed = sh(&dir, &format!("gzip -nc {level}"), &data);
            assert_eq!(deflate::gunzip(&packed, len).unwrap(), data, "{len} bytes, {level}");
            if len > 0 {
                assert!(deflate::gunzip(&packed, len - 1).is_err(), "a bomb would fill the memory");
            }
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn packs_what_others_unpack() {
    let mut rng = Rng(5);
    for len in (0..40).chain([257, 258, 259, 5000, 100_000]) {
        let data = text(len, &mut rng);
        let packed = deflate::zlib(&data);
        assert_eq!(deflate::unzlib(&packed, len).unwrap(), (data, packed.len()));
    }
    let same = vec![b'a'; 100_000];
    assert!(deflate::zlib(&same).len() < 1000);
}

#[test]
fn damaged_data_is_refused() {
    let mut rng = Rng(7);
    let good = deflate::zlib(&text(3000, &mut rng));
    let rounds = if cfg!(debug_assertions) { 2000 } else { 100_000 };
    for _ in 0..rounds {
        let mut bad = good.clone();
        for _ in 0..1 + rng.next() % 3 {
            let i = rng.next() % bad.len();
            bad[i] ^= 1 << (rng.next() % 8);
        }
        bad.truncate(bad.len() - rng.next() % 2 * (rng.next() % 50));
        // Bits that mean nothing, such as those that fill the last byte, may differ.
        if let Ok((data, _)) = deflate::unzlib(&bad, 100_000) {
            assert_eq!(deflate::zlib(&data), good);
        }
        let noise: Vec<u8> = [0x78, 1].into_iter().chain((0..40).map(|_| rng.next() as u8)).collect();
        let _ = deflate::unzlib(&noise, 100_000);
    }
}

#[test]
fn archives_stay_in_their_folder() {
    let dir = folder("tar");
    let long = "d/".repeat(60) + "name";
    sh(&dir, &format!("mkdir -p a $(dirname {long}) && echo hi > a/b && echo long > {long} && ln -s /etc/passwd link"), b"");
    let tar = sh(&dir, "tar cf - ./a d", b"");
    let list = tar::entries(&tar).unwrap();
    let file = |p: &str| list.iter().find(|e| e.path == p && !e.dir).map(|e| e.data);
    assert_eq!((file("a/b"), file(&long)), (Some(&b"hi\n"[..]), Some(&b"long\n"[..])));
    assert!(list.iter().any(|e| e.path == "a" && e.dir));
    assert!(tar::entries(&sh(&dir, "tar cf - link", b"")).is_err());
    assert!(tar::entries(&sh(&dir, "tar cPf - ../$(basename $PWD)/a", b"")).is_err());
    let mut rng = Rng(1);
    for _ in 0..20_000 {
        let mut bad = tar[..4096.min(tar.len())].to_vec();
        let i = rng.next() % bad.len();
        bad[i] = rng.next() as u8;
        let _ = tar::entries(&bad);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn packages_need_the_signature_of_their_author() {
    let dir = folder("sign");
    let signed = [&package::APP[..], b"content"].concat();
    std::fs::write(dir.join("text"), &signed).unwrap();
    let out = sh(&dir, "openssl genpkey -algorithm ed25519 -out key 2>/dev/null; openssl pkeyutl -sign -inkey key -rawin -in text; openssl pkey -in key -pubout -outform DER | tail -c 32", b"");
    let (sig, key) = out.split_at(64);
    let file = [&package::APP[..], key, sig, b"content"].concat();
    let (k, content) = package::check(package::APP, &file).unwrap();
    assert_eq!((&k[..], content, package::key_text(&k).len()), (key, &b"content"[..], 64));
    for i in 0..file.len() {
        let mut bad = file.clone();
        bad[i] ^= 1;
        assert!(package::check(package::APP, &bad).is_err());
        assert!(package::check(package::APP, &file[..i]).is_err());
    }
    // An index is not an app, even with its head exchanged.
    let index = [&package::INDEX[..], &file[16..]].concat();
    assert!(package::check(package::INDEX, &index).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

/// Everything in repositories that Git made is read, alone and packed, and what is
/// written here Git reads.
#[test]
fn repositories_of_git() {
    let dir = folder("git");
    let git = |line: &str| String::from_utf8(sh(&dir, &format!("export GIT_CONFIG_GLOBAL=/dev/null; {line}"), b"")).unwrap();
    git("git init -q -b main . && git config user.name Me && git config user.email me@example.org");
    let mut rng = Rng(9);
    let mut body = text(20_000, &mut rng);
    for i in 0..12 {
        std::fs::create_dir_all(dir.join("src/deep")).unwrap();
        std::fs::write(dir.join("src/deep/big"), &body).unwrap();
        std::fs::write(dir.join(format!("src/file{i}")), format!("{i}\n")).unwrap();
        std::fs::write(dir.join("src.txt"), "sorts before src/\n").unwrap();
        git(&format!("git add . && git commit -qm 'Number {i}'"));
        let at = rng.next() % body.len();
        body.splice(at..at, b"another line\n".iter().copied());
    }
    let objects = |dir: &std::path::Path| -> Vec<(Id, String)> {
        let out = String::from_utf8(sh(dir, "git cat-file --batch-all-objects --batch-check", b"")).unwrap();
        out.lines().map(|l| (unhex(&l[..40]).unwrap(), l[41..].into())).collect()
    };
    let same = |(kind, data): Object, id: &Id, what: &str| {
        assert_eq!(name(kind, &data), *id);
        assert_eq!(format!("{} {}", kind.name(), data.len()), what);
    };
    let all = objects(&dir);
    assert!(all.len() > 50);
    for (id, what) in &all {
        let h = hex(id);
        same(read_loose(&std::fs::read(dir.join(format!(".git/objects/{}/{}", &h[..2], &h[2..]))).unwrap()).unwrap(), id, what);
    }
    // The index, its trees, and the last commit.
    let staged = index(&std::fs::read(dir.join(".git/index")).unwrap()).unwrap();
    assert_eq!(staged.len(), 14);
    let made = trees(&staged.iter().map(|s| (s.path.clone(), s.mode, s.id)).collect::<Vec<_>>());
    let root = made.last().unwrap();
    assert_eq!(hex(&root.0), git("git rev-parse HEAD^{tree}").trim());
    assert_eq!(tree(&root.1).unwrap().iter().map(|e| e.1.as_str()).collect::<Vec<_>>(), ["src.txt", "src"]);
    let head = unhex(git("git rev-parse HEAD").trim()).unwrap();
    // Packed, as differences.
    git("git gc -q --aggressive");
    let file = |end: &str| {
        let f = std::fs::read_dir(dir.join(".git/objects/pack")).unwrap().map(|e| e.unwrap().path()).find(|p| p.to_str().unwrap().ends_with(end)).unwrap();
        std::fs::read(f).unwrap()
    };
    let pack = Pack { index: file(".idx"), data: file(".pack") };
    for (id, what) in &all {
        same(pack.read(pack.find(id).unwrap(), &mut |_| None).unwrap(), id, what);
    }
    assert_eq!(pack.find(&[7; 20]), None);
    assert_eq!(pack.like(&hex(&head)[..12]), [head]);
    let last = commit(&pack.read(pack.find(&head).unwrap(), &mut |_| None).unwrap().1).unwrap();
    assert_eq!((last.tree, last.parents.len(), last.text.as_str()), (root.0, 1, "Number 11\n"));
    // A commit and an index from here.
    let new = write_commit(&Commit { parents: vec![head], text: "From IronMind\n".into(), ..last });
    let id = hex(&name(Kind::Commit, &new));
    std::fs::create_dir_all(dir.join(format!(".git/objects/{}", &id[..2]))).unwrap();
    std::fs::write(dir.join(format!(".git/objects/{}/{}", &id[..2], &id[2..])), loose(Kind::Commit, &new)).unwrap();
    std::fs::write(dir.join(".git/index"), write_index(&staged)).unwrap();
    git(&format!("git update-ref refs/heads/main {id}"));
    assert_eq!(git("git log -1 --format=%s"), "From IronMind\n");
    assert_eq!(git("git fsck --strict 2>&1; git status --porcelain"), "");
    // Damage.
    for _ in 0..3000 {
        let mut bad = Pack { index: pack.index.clone(), data: pack.data.clone() };
        for _ in 0..8 {
            let (i, k) = (rng.next() % bad.data.len(), rng.next() % bad.index.len());
            (bad.data[i], bad.index[k]) = (rng.next() as u8, rng.next() as u8);
        }
        let (id, _) = &all[rng.next() % all.len()];
        if let Some(at) = bad.find(id) {
            let _ = bad.read(at, &mut |_| None);
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}
