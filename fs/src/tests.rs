use super::*;
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone)]
enum Op {
    Write(u64, Vec<u8>),
    Flush,
}

/// A disk in memory that records what was done to it, and can be told to fail.
#[derive(Clone)]
struct Mem {
    data: Vec<u8>,
    log: Rc<RefCell<Vec<Op>>>,
    /// Operations left before every write and flush fails.
    life: Rc<RefCell<usize>>,
}

impl Mem {
    fn new(blocks: usize) -> Self {
        Mem { data: vec![0; blocks * BLOCK], log: Default::default(), life: Rc::new(RefCell::new(usize::MAX)) }
    }
    fn spend(&self) -> Result<()> {
        let mut life = self.life.borrow_mut();
        *life = life.checked_sub(1).ok_or(Error::Disk)?;
        Ok(())
    }
}

fn apply(data: &mut [u8], block: u64, bytes: &[u8]) {
    data[block as usize * BLOCK..][..bytes.len()].copy_from_slice(bytes);
}

impl Disk for Mem {
    fn blocks(&self) -> u64 {
        (self.data.len() / BLOCK) as u64
    }
    fn read(&mut self, block: u64, buf: &mut [u8]) -> Result<()> {
        assert_eq!(buf.len() % BLOCK, 0);
        buf.copy_from_slice(&self.data[block as usize * BLOCK..][..buf.len()]);
        Ok(())
    }
    fn write(&mut self, block: u64, buf: &[u8]) -> Result<()> {
        assert_eq!(buf.len() % BLOCK, 0);
        self.spend()?;
        apply(&mut self.data, block, buf);
        self.log.borrow_mut().push(Op::Write(block, buf.to_vec()));
        Ok(())
    }
    fn flush(&mut self) -> Result<()> {
        self.spend()?;
        self.log.borrow_mut().push(Op::Flush);
        Ok(())
    }
}

fn format(blocks: usize) -> Fs<Mem> {
    Fs::format(Mem::new(blocks)).map_err(|e| e.1).unwrap()
}
fn mount(disk: Mem) -> Result<Fs<Mem>> {
    Fs::mount(disk).map_err(|e| e.1)
}
fn get(fs: &mut Fs<Mem>, path: &str) -> Result<Vec<u8>> {
    let mut buf = vec![0; fs.size(path)? as usize];
    fs.read(path, &mut buf)?;
    Ok(buf)
}
fn pattern(len: usize, seed: usize) -> Vec<u8> {
    (0..len).map(|i| (i * 31 + i / 4096 * 7 + seed) as u8).collect()
}

/// Every file and folder with its contents.
fn contents(fs: &mut Fs<Mem>) -> Vec<(String, Option<Vec<u8>>)> {
    let paths: Vec<(String, bool)> = fs.nodes.iter().map(|(p, n)| (p.clone(), n.dir)).collect();
    paths.into_iter().map(|(p, dir)| { let c = (!dir).then(|| get(fs, &p).unwrap()); (p, c) }).collect()
}

#[test]
fn crc_matches_the_standard() {
    assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
}

#[test]
fn files_survive_remounting() {
    let mut fs = format(256);
    fs.make_dir("/models").unwrap();
    for (name, len) in [("a", 0), ("b", 1), ("c", 4096), ("d", 4097), ("models/e", 100_000)] {
        fs.write(name, &pattern(len, len)).unwrap();
        assert_eq!(get(&mut fs, name).unwrap(), pattern(len, len));
    }
    fs.write("b", &pattern(9000, 1)).unwrap();
    let before = contents(&mut fs);
    let mut again = mount(fs.into_disk()).unwrap();
    assert_eq!(contents(&mut again), before);
    assert_eq!(get(&mut again, "/b").unwrap(), pattern(9000, 1));
}

#[test]
fn folders() {
    let mut fs = format(256);
    assert_eq!(fs.write("x/y", b"1"), Err(Error::NotDirectory));
    fs.make_dir("x").unwrap();
    fs.write("x/y", b"1").unwrap();
    fs.write("x2", b"2").unwrap();
    fs.make_dir("x/sub").unwrap();
    let names = |fs: &Fs<Mem>, p: &str| fs.list(p).unwrap().into_iter().map(|e| e.name).collect::<Vec<_>>();
    assert_eq!(names(&fs, "/"), ["x", "x2"]);
    assert_eq!(names(&fs, "/x/"), ["sub", "y"]);
    assert_eq!(fs.remove("x"), Err(Error::NotEmpty));
    assert_eq!(fs.make_dir("x"), Err(Error::Exists));
    assert_eq!(fs.write("x", b""), Err(Error::IsDirectory));
    assert_eq!(fs.rename("x", "x/sub/z"), Err(Error::BadName));
    assert_eq!(fs.rename("x", "x2"), Err(Error::Exists));
    fs.rename("x", "moved").unwrap();
    assert_eq!(get(&mut fs, "moved/y").unwrap(), b"1");
    assert_eq!(names(&fs, ""), ["moved", "x2"]);
    assert_eq!(fs.size("x/y"), Err(Error::NotFound));
    for bad in ["../x", "a/./b", "a\nb", "", "/"] {
        assert!(fs.write(bad, b"").is_err(), "{bad:?}");
    }
}

#[test]
fn a_full_disk_still_allows_deleting() {
    let mut fs = format(64);
    let (_, total) = fs.usage();
    fs.write("keep", b"safe").unwrap();
    fs.write("big", &pattern(total as usize - BLOCK, 3)).unwrap();
    assert_eq!(fs.usage().0, total);
    assert_eq!(fs.write("more", b"x"), Err(Error::NoSpace));
    assert_eq!(get(&mut fs, "keep").unwrap(), b"safe");
    fs.remove("big").unwrap();
    fs.write("more", b"x").unwrap();
    assert_eq!(fs.usage().0, 2 * BLOCK as u64);
}

#[test]
fn fragmented_space_is_usable() {
    let mut fs = format(128);
    for i in 0..20 {
        fs.write(&format!("f{i}"), &pattern(2 * BLOCK, i)).unwrap();
    }
    for i in (0..20).step_by(2) {
        fs.remove(&format!("f{i}")).unwrap();
    }
    let (used, total) = fs.usage();
    let data = pattern((total - used) as usize, 99);
    fs.write("all", &data).unwrap();
    let mut fs = mount(fs.into_disk()).unwrap();
    assert_eq!(get(&mut fs, "all").unwrap(), data);
    assert_eq!(get(&mut fs, "f7").unwrap(), pattern(2 * BLOCK, 7));
}

#[test]
fn too_many_files_is_refused_cleanly() {
    let mut fs = format(64);
    let mut made = 0;
    let error = loop {
        match fs.make_dir(&format!("{made:0>200}")) {
            Ok(()) => made += 1,
            Err(e) => break e,
        }
    };
    assert_eq!(error, Error::TooManyFiles);
    assert_eq!(mount(fs.into_disk()).unwrap().list("").unwrap().len(), made);
}

#[test]
fn files_stop_before_memory_does() {
    let mut fs = format(4096);
    fs.write("old", b"1").unwrap();
    fs.spare = 100_000;
    let fill = |fs: &mut Fs<Mem>| (0..).find_map(|n| fs.make_dir(&format!("{n:0>100}")).err().map(|e| (n, e))).unwrap();
    // With a smaller table less is left over, so the caller says so each time.
    let (live, error) = fill(&mut fs);
    assert_eq!(error, Error::NoMemory);
    assert!((20..200).contains(&live), "{live}");
    // Deleting goes on.
    fs.remove("old").unwrap();
    fs.spare = 60_000;
    assert_eq!(fs.hold("too large", ROOT), Err(Error::NoMemory));
    // Held changes stop as well, and can be dropped.
    fs.spare = 1_000_000;
    let id = fs.hold("many", ROOT).unwrap();
    let (held, error) = fs.within(id, |fs| Ok((live..).find_map(|n| fs.make_dir(&format!("{n:0>100}")).err().map(|e| (n, e))).unwrap())).unwrap();
    assert_eq!(error, Error::NoMemory);
    assert!(held < 5000, "{held}");
    assert_eq!(fs.accept(id, ROOT).map_err(|r| r.why), Err(Error::NoMemory));
    assert_eq!(fs.changes(id), Err(Error::NoMemory));
    fs.discard(id, None).unwrap();
    fs.spare = 50_000;
    assert_eq!(fs.list(""), Err(Error::NoMemory));
    assert_eq!(mount(fs.into_disk()).unwrap().list("").unwrap().len(), live);
}

#[test]
fn other_disks_are_recognised_as_foreign() {
    assert_eq!(mount(Mem::new(256)).err(), Some(Error::NotFormatted));
    let mut disk = Mem::new(256);
    disk.data.fill(0x5A);
    assert_eq!(mount(disk).err(), Some(Error::NotFormatted));
}

#[test]
fn damage_is_detected() {
    let mut fs = format(256);
    fs.write("f", &pattern(5000, 1)).unwrap();
    let start = fs.nodes["f"].extents[0].start as usize;
    let mut disk = fs.into_disk();
    disk.data[start * BLOCK + 4500] ^= 1;
    assert_eq!(get(&mut mount(disk.clone()).unwrap(), "f"), Err(Error::Corrupt));
    // Damage to any byte of the metadata must never crash or go unnoticed.
    for at in (0..data_start(256) as usize * BLOCK).step_by(13) {
        let mut d = disk.clone();
        d.data[at] ^= 0x40;
        let _ = mount(d);
    }
    disk.data[..2 * BLOCK].iter_mut().skip(16).for_each(|b| *b ^= 1);
    assert_eq!(mount(disk).err(), Some(Error::Corrupt));
}

/// Cut the power at every point of a series of changes. The disk may have kept
/// any part of what was written since the last flush, even half a write.
#[test]
fn power_cuts_leave_the_old_or_the_new_state() {
    let mut fs = format(96);
    fs.write("a", &pattern(6000, 1)).unwrap();
    let steps: [fn(&mut Fs<Mem>); 7] = [
        |fs| fs.write("a", &pattern(9000, 2)).unwrap(),
        |fs| fs.make_dir("d").unwrap(),
        |fs| fs.write("d/b", &pattern(20_000, 3)).unwrap(),
        |fs| fs.remove("a").unwrap(),
        |fs| fs.write("c", &pattern(30_000, 4)).unwrap(),
        |fs| fs.rename("d", "e").unwrap(),
        |fs| fs.write("c", b"short").unwrap(),
    ];
    let mut cuts = 0;
    for step in steps {
        let base = fs.disk.data.clone();
        let old = contents(&mut fs);
        fs.disk.log.borrow_mut().clear();
        step(&mut fs);
        let new = contents(&mut fs);
        let log = fs.disk.log.borrow().clone();

        for cut in 0..=log.len() {
            // Everything before the last flush is safe, the rest is uncertain.
            let safe = log[..cut].iter().rposition(|op| matches!(op, Op::Flush)).map_or(0, |i| i + 1);
            let mut kept = base.clone();
            for op in &log[..safe] {
                if let Op::Write(b, bytes) = op {
                    apply(&mut kept, *b, bytes);
                }
            }
            let pending: Vec<_> =
                log[safe..cut].iter().filter_map(|op| if let Op::Write(b, d) = op { Some((*b, d)) } else { None }).collect();
            assert!(pending.len() < 10);
            for mask in 0..1u32 << pending.len() {
                for torn in [false, true] {
                    let mut data = kept.clone();
                    for (i, (b, bytes)) in pending.iter().enumerate() {
                        if mask >> i & 1 == 1 {
                            let keep = if torn { bytes.len() / 2 / 512 * 512 } else { bytes.len() };
                            apply(&mut data, *b, &bytes[..keep]);
                        }
                    }
                    let mut after = mount(Mem { data, ..Mem::new(0) }).expect("must mount after a power cut");
                    let state = contents(&mut after);
                    assert!(state == old || state == new, "mixed state after cut {cut}");
                    if cut == log.len() {
                        assert!(state == new, "a finished change was lost");
                    }
                    // The survivor must also accept new changes.
                    after.write("later", &pattern(5000, 9)).unwrap();
                    assert_eq!(get(&mut after, "later").unwrap(), pattern(5000, 9));
                    cuts += 1;
                }
            }
        }
    }
    println!("{cuts} power cuts simulated");
    assert!(cuts > 100);
}

#[test]
fn write_errors_never_lose_the_old_state() {
    for life in 0..8 {
        let mut fs = format(128);
        fs.write("a", b"old").unwrap();
        *fs.disk.life.borrow_mut() = life;
        let result = fs.write("a", &pattern(5000, 1));
        *fs.disk.life.borrow_mut() = usize::MAX;
        let mut again = mount(fs.disk.clone()).unwrap();
        let now = get(&mut again, "a").unwrap();
        assert!(now == b"old" || now == pattern(5000, 1));
        if result.is_ok() {
            assert_eq!(now, pattern(5000, 1));
        }
        // After an unclear failure the file system refuses to write.
        if fs.read_only {
            assert_eq!(fs.remove("a"), Err(Error::ReadOnly));
        }
    }
}

#[test]
fn files_can_be_read_in_parts() {
    let mut fs = format(256);
    // Leave gaps, so that the big file ends up in several pieces.
    for i in 0..40 {
        fs.write(&std::format!("/{i}"), &pattern(5 * BLOCK, i)).unwrap();
    }
    for i in (0..40).step_by(2) {
        fs.remove(&std::format!("/{i}")).unwrap();
    }
    let data = pattern(60 * BLOCK + 123, 9);
    fs.write("/big", &data).unwrap();
    assert!(fs.nodes["big"].extents.len() > 3);
    let version = fs.version("/big").unwrap();
    for step in [BLOCK, 3 * BLOCK, 7 * BLOCK, 64 * BLOCK] {
        let (mut crc, mut at) = (Crc::START, 0);
        while at < data.len() {
            let mut part = vec![0; step.min(data.len() - at)];
            fs.read_at("/big", version, at as u64, &mut part).unwrap();
            assert!(part == data[at..][..part.len()], "at {at}, step {step}");
            crc.add(&part);
            at += part.len();
        }
        assert!(version.matches(crc));
        crc.add(&[0]);
        assert!(!version.matches(crc));
    }
    fs.write("/big", &pattern(60 * BLOCK + 123, 10)).unwrap();
    assert_eq!(fs.read_at("/big", version, 0, &mut [0; BLOCK]), Err(Error::NotFound), "changed while reading");
}

#[test]
fn checksums_of_parts_combine_into_the_whole() {
    let data: Vec<u8> = (0..5000u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect();
    for cut in [0, 1, 8, 1000, 4999, 5000] {
        let mut c = Crc::START;
        c.add(&data[..cut]);
        c.append(crc32(&data[cut..]), (data.len() - cut) as u64);
        let mut whole = Crc::START;
        whole.add(&data);
        assert_eq!(c.0, whole.0, "cut at {cut}");
    }
}

#[test]
fn checksums_do_not_depend_on_how_data_is_split() {
    // Any split of the data gives the same result as one byte at a time.
    let data: Vec<u8> = (0..1000u32).map(|i| (i * 7919 % 251) as u8).collect();
    let slow = !data.iter().fold(!0u32, |c, &b| CRC_TABLE[((c ^ b as u32) & 255) as usize] ^ (c >> 8));
    for cut in [0, 1, 7, 8, 13, 999] {
        let mut crc = Crc::START;
        crc.add(&data[..cut]);
        crc.add(&data[cut..]);
        assert_eq!(!crc.0, slow, "cut at {cut}");
    }
}


#[test]
fn rights_follow_owners() {
    let (bob, eve) = (1000, 1001);
    let mut fs = format(256);
    fs.make_dir_as("/home", ROOT, READ).unwrap();
    fs.make_dir_as("/home/bob", bob, 0).unwrap();
    fs.make_dir_as("/tmp", ROOT, READ | WRITE).unwrap();
    fs.write_as("/home/bob/notes", b"mine", bob).unwrap();
    fs.write("/readme", b"hi").unwrap();
    let ok = |fs: &Fs<Mem>, p, u, n| fs.allowed(p, u, n).is_ok();
    // Bob owns his home; Eve cannot even look into it.
    assert!(ok(&fs, "/home/bob/notes", bob, Need::Read) && ok(&fs, "/home/bob/new", bob, Need::Create));
    assert_eq!(fs.allowed("/home/bob/notes", eve, Need::Read), Err(Error::Denied));
    assert_eq!(fs.allowed("/home/bob", eve, Need::Read), Err(Error::Denied));
    // Everyone reads system files, only root changes them or adds to the top.
    assert!(ok(&fs, "/readme", eve, Need::Read) && !ok(&fs, "/readme", eve, Need::Change));
    assert!(!ok(&fs, "/mine", eve, Need::Create) && ok(&fs, "/mine", ROOT, Need::Create));
    // A missing file is "not found" for those who may look.
    assert!(ok(&fs, "/nothere", eve, Need::Read));
    // In /tmp anyone creates, but only takes away their own.
    fs.write_as("/tmp/b", b"", bob).unwrap();
    assert!(ok(&fs, "/tmp/e", eve, Need::Create) && ok(&fs, "/tmp/b", bob, Need::Remove));
    assert!(!ok(&fs, "/tmp/b", eve, Need::Remove) && !ok(&fs, "/tmp/b", eve, Need::Change));
    // Opening a file up.
    fs.chmod("/home/bob", READ).unwrap();
    fs.chmod("/home/bob/notes", READ | WRITE).unwrap();
    assert!(ok(&fs, "/home/bob/notes", eve, Need::Change) && !ok(&fs, "/home/bob/x", eve, Need::Create));
    // A new file is its writer's; a changed one keeps its owner.
    fs.write_as("/home/bob/notes", b"changed", eve).unwrap();
    assert_eq!((fs.stat("/home/bob/notes").unwrap().owner, fs.stat("/tmp/b").unwrap().owner), (bob, bob));
    fs.chown("/tmp/b", eve).unwrap();
    assert_eq!(fs.stat("/tmp/b").unwrap().owner, eve);
    // All of it survives a restart.
    let fs = Fs::mount(fs.into_disk()).map_err(|e| e.1).unwrap();
    assert_eq!(fs.stat("/home/bob").unwrap().mode, READ);
    assert_eq!(fs.stat("/tmp/b").unwrap().owner, eve);
}

#[test]
fn find_skips_closed_folders() {
    let mut fs = format(256);
    for d in ["/a", "/a/deep", "/b"] {
        fs.make_dir(d).unwrap();
    }
    fs.make_dir_as("/secret", 7, 0).unwrap();
    for f in ["/a/x.txt", "/a/deep/y.txt", "/b/z.rs", "/secret/s.txt", "/top.txt"] {
        fs.write(f, b"").unwrap();
    }
    let txt = |fs: &Fs<Mem>, at, user| {
        fs.find(at, user, |n, _| n.ends_with(".txt")).unwrap().into_iter().map(|(p, _)| p).collect::<Vec<_>>()
    };
    assert_eq!(txt(&fs, "/", 5), ["/a/deep/y.txt", "/a/x.txt", "/top.txt"]);
    assert_eq!(txt(&fs, "/", ROOT), ["/a/deep/y.txt", "/a/x.txt", "/secret/s.txt", "/top.txt"]);
    assert_eq!(txt(&fs, "/a", 5), ["/a/deep/y.txt", "/a/x.txt"]);
    assert_eq!(fs.find("/secret", 5, |_, _| true), Err(Error::Denied));
    assert_eq!(fs.find("/top.txt", 5, |_, _| true), Err(Error::NotDirectory));
}

#[test]
fn version_1_disks_still_mount() {
    let mut fs = format(256);
    fs.make_dir("/d").unwrap();
    fs.write("/d/f", b"old data").unwrap();
    let mut disk = fs.into_disk();
    // Rewrite the newest state the way version 1 stored it: no owners or rights.
    let mut b = vec![0; BLOCK];
    let s = (0..2u64)
        .filter_map(|i| {
            disk.read(i, &mut b).unwrap();
            Superblock::parse(&b)
        })
        .max_by_key(|s| s.generation)
        .unwrap();
    let area = catalog_blocks(s.blocks);
    let mut cat = vec![0; (s.catalog_len as usize).next_multiple_of(BLOCK)];
    disk.read(2 + (s.generation % 2) * area, &mut cat).unwrap();
    cat.truncate(s.catalog_len as usize);
    let nodes = parse_catalog(&cat, 2).unwrap();
    let mut old = Vec::new();
    old.extend((nodes.len() as u32).to_le_bytes());
    for (path, n) in &nodes {
        old.extend((path.len() as u16).to_le_bytes());
        old.extend(path.as_bytes());
        old.push(n.dir as u8);
        old.extend(n.size.to_le_bytes());
        old.extend(n.crc.to_le_bytes());
        old.extend((n.extents.len() as u32).to_le_bytes());
        for e in &n.extents {
            old.extend(e.start.to_le_bytes());
            old.extend(e.len.to_le_bytes());
        }
    }
    let superblock = Superblock { version: 1, catalog_len: old.len() as u64, catalog_crc: crc32(&old), ..s };
    old.resize(old.len().next_multiple_of(BLOCK), 0);
    disk.write(2 + (s.generation % 2) * area, &old).unwrap();
    disk.write(s.generation % 2, &superblock.to_block_as(1)).unwrap();
    let mut fs = Fs::mount(disk).map_err(|e| e.1).unwrap();
    let mut buf = vec![0; 8];
    fs.read("/d/f", &mut buf).unwrap();
    assert_eq!((&buf[..], fs.stat("/d/f").unwrap().owner, fs.stat("/d").unwrap().mode), (&b"old data"[..], ROOT, READ));
    // The first change writes version 2, and it reads back.
    fs.chmod("/d/f", 0).unwrap();
    let fs = Fs::mount(fs.into_disk()).map_err(|e| e.1).unwrap();
    assert_eq!(fs.stat("/d/f").unwrap().mode, 0);
}

#[test]
#[ignore]
fn find_speed() {
    let mut fs = format(1 << 16);
    let mut nodes = fs.nodes.clone();
    for d in 0..400 {
        nodes.insert(format!("d{d}"), Node { dir: true, size: 0, crc: 0, extents: Vec::new(), owner: ROOT, mode: READ });
        for f in 0..50 {
            nodes.insert(format!("d{d}/file{f}.txt"), Node { dir: false, size: 0, crc: 0, extents: Vec::new(), owner: ROOT, mode: READ });
        }
    }
    fs.nodes = nodes;
    let t = std::time::Instant::now();
    let hits = fs.find("/", 1000, |n, _| n == "file7.txt").unwrap().len();
    let one = t.elapsed();
    let t = std::time::Instant::now();
    let mut found = 0;
    for d in fs.list("/").unwrap() {
        found += fs.list(&format!("/{}", d.name)).unwrap().iter().filter(|e| e.name == "file7.txt").count();
    }
    let each = t.elapsed();
    println!("20400 entries: one pass {one:?} ({hits} hits), folder by folder {each:?} ({found} hits)");
}

#[test]
fn folded_crc_matches_bit_by_bit() {
    // The definition, one bit at a time.
    fn slow(data: &[u8]) -> u32 {
        let mut c = !0u32;
        for &b in data {
            c ^= b as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { c >> 1 ^ 0xEDB8_8320 } else { c >> 1 };
            }
        }
        !c
    }
    let mut seed = 7u64;
    let data: Vec<u8> = (0..5000)
        .map(|_| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as u8
        })
        .collect();
    // Lengths below, at and past each step of the folding, at odd starts.
    for len in [0, 1, 15, 16, 63, 64, 65, 79, 80, 127, 128, 129, 191, 192, 255, 256, 1000, 4096, 4999] {
        for start in [0, 1, 3] {
            let part = &data[start..(start + len).min(data.len())];
            assert_eq!(crc32(part), slow(part), "{len} bytes from {start}");
        }
    }
    // Added in pieces, as files are read.
    let mut c = Crc::START;
    for piece in data.chunks(777) {
        c.add(piece);
    }
    assert_eq!(!c.0, slow(&data));
}

/// Files and folders of `fs` as `held` changes have them.
fn contents_within(fs: &mut Fs<Mem>, id: u32) -> Vec<(String, Option<Vec<u8>>)> {
    fs.within(id, |fs| Ok(contents(fs))).unwrap()
}

#[test]
fn held_changes_show_only_to_their_maker() {
    let mut fs = format(256);
    fs.make_dir("src").unwrap();
    fs.write("src/a", b"one").unwrap();
    fs.write("src/b", b"two").unwrap();
    let before = contents(&mut fs);
    let id = fs.hold("test", ROOT).unwrap();
    fs.within(id, |fs| {
        fs.write("src/a", b"ONE")?;
        fs.remove("src/b")?;
        fs.make_dir("src/new")?;
        fs.write("src/new/c", &pattern(9000, 5))?;
        fs.rename("src/new", "src/newer")
    })
    .unwrap();
    assert_eq!(contents(&mut fs), before);
    assert_eq!(fs.within(id, |fs| get(fs, "src/a")).unwrap(), b"ONE");
    assert_eq!(fs.read_before(id, "/src/a").unwrap(), b"one");
    let paths: Vec<String> = fs.changes(id).unwrap().into_iter().map(|c| c.path).collect();
    assert_eq!(paths, ["src/a", "src/b", "src/newer", "src/newer/c"]);
    assert_eq!(fs.held()[0].changes, 4);

    let wanted = contents_within(&mut fs, id);
    assert_eq!(fs.accept(id, ROOT), Ok(4));
    assert_eq!(contents(&mut fs), wanted);
    assert_eq!(fs.accept(id, ROOT).unwrap_err().why, Error::NotHeld);
    let mut again = mount(fs.into_disk()).unwrap();
    assert_eq!(contents(&mut again), wanted);
}

#[test]
fn many_held_files_need_one_commit() {
    let mut fs = format(2048);
    fs.disk.log.borrow_mut().clear();
    let id = fs.hold("copy", ROOT).unwrap();
    fs.within(id, |fs| (0..500).try_for_each(|i| fs.write(&format!("f{i}"), &pattern(5000, i)))).unwrap();
    assert_eq!(fs.accept(id, ROOT), Ok(500));
    let flushes = fs.disk.log.borrow().iter().filter(|o| matches!(o, Op::Flush)).count();
    assert_eq!(flushes, 2);
}

#[test]
fn accepting_refuses_what_changed_meanwhile() {
    let mut fs = format(512);
    for p in ["d", "e"] {
        fs.make_dir(p).unwrap();
    }
    fs.write("a", b"old").unwrap();
    fs.write("d/x", b"old").unwrap();
    // The same bytes written again are a change too.
    let id = fs.hold("edit", ROOT).unwrap();
    fs.within(id, |fs| fs.write("a", b"mine")).unwrap();
    fs.write("a", b"old").unwrap();
    assert_eq!(fs.accept(id, ROOT), Err(Refused { path: "a".into(), why: Error::Exists }));
    assert_eq!(get(&mut fs, "a").unwrap(), b"old");
    // Taking the file out leaves the rest acceptable.
    fs.within(id, |fs| fs.write("b", b"mine")).unwrap();
    fs.discard(id, Some("/a")).unwrap();
    assert_eq!(fs.accept(id, ROOT), Ok(1));
    assert_eq!((get(&mut fs, "a").unwrap(), get(&mut fs, "b").unwrap()), (b"old".to_vec(), b"mine".to_vec()));
    // A folder that got a new file is not removed under it.
    let id = fs.hold("rm", ROOT).unwrap();
    fs.within(id, |fs| fs.remove("d/x").and_then(|_| fs.remove("d"))).unwrap();
    fs.write("d/y", b"new").unwrap();
    assert_eq!(fs.accept(id, ROOT).unwrap_err().why, Error::NotEmpty);
    // A file whose folder is gone has no place.
    let id = fs.hold("add", ROOT).unwrap();
    fs.within(id, |fs| fs.write("e/z", b"new")).unwrap();
    fs.remove("e").unwrap();
    assert_eq!(fs.accept(id, ROOT).unwrap_err().why, Error::NotDirectory);
}

#[test]
fn accepting_needs_the_rights() {
    let mut fs = format(256);
    fs.make_dir_as("home", 5, READ).unwrap();
    fs.write_as("home/a", b"x", 5).unwrap();
    for (path, bad) in [("home/a", 6), ("home/new", 6), ("top", 5)] {
        let id = fs.hold("app", 5).unwrap();
        fs.within(id, |fs| fs.write_as(path, b"y", 5)).unwrap();
        assert_eq!(fs.accept(id, bad), Err(Refused { path: path.into(), why: Error::Denied }), "{path}");
        fs.discard(id, None).unwrap();
    }
    let id = fs.hold("app", 5).unwrap();
    fs.within(id, |fs| fs.make_dir_as("home/d", 5, READ).and_then(|_| fs.write_as("home/d/f", b"y", 5))).unwrap();
    assert_eq!(fs.accept(id, 5), Ok(2));
}

#[test]
fn discarding_gives_the_space_back() {
    let mut fs = format(256);
    fs.write("a", &pattern(20 * BLOCK, 1)).unwrap();
    let (used, total) = fs.usage();
    let id = fs.hold("big", ROOT).unwrap();
    // Written again and again, it needs the space of one only.
    for i in 0..40 {
        fs.within(id, |fs| fs.write("a", &pattern(40 * BLOCK, i))).unwrap();
    }
    // Held changes cannot take the last of the disk from the live files.
    let rest = (total - used) as usize;
    assert_eq!(fs.within(id, |fs| fs.write("b", &pattern(rest - 40 * BLOCK, 1))), Err(Error::NoSpace));
    fs.write("live", &pattern(5 * BLOCK, 2)).unwrap();
    // What the held work started from stays readable after the live file is gone.
    fs.remove("a").unwrap();
    assert_eq!(fs.read_before(id, "a").unwrap(), pattern(20 * BLOCK, 1));
    fs.write("live2", &pattern(30 * BLOCK, 3)).unwrap();
    assert_eq!(fs.within(id, |fs| get(fs, "a")).unwrap(), pattern(40 * BLOCK, 39));
    fs.discard(id, None).unwrap();
    assert_eq!(fs.usage().0, 35 * BLOCK as u64);
}

#[test]
fn a_restored_file_brings_its_folder_back() {
    let mut fs = format(256);
    fs.make_dir("d").unwrap();
    fs.write("d/x", b"1").unwrap();
    let id = fs.hold("rm", ROOT).unwrap();
    fs.within(id, |fs| fs.remove("d/x").and_then(|_| fs.remove("d"))).unwrap();
    fs.discard(id, Some("d/x")).unwrap();
    assert_eq!(fs.accept(id, ROOT), Ok(0));
    assert_eq!(get(&mut fs, "d/x").unwrap(), b"1");
}

#[test]
fn a_power_cut_accepts_all_or_nothing() {
    let mut fs = format(512);
    for i in 0..10 {
        fs.write(&format!("old{i}"), &pattern(3000, i)).unwrap();
    }
    let before = contents(&mut fs);
    let start = fs.disk.data.clone();
    fs.disk.log.borrow_mut().clear();
    let id = fs.hold("work", ROOT).unwrap();
    fs.within(id, |fs| {
        for i in 0..30 {
            fs.write(&format!("new{i}"), &pattern(5000, i))?;
        }
        (0..5).try_for_each(|i| fs.remove(&format!("old{i}")))
    })
    .unwrap();
    fs.accept(id, ROOT).unwrap();
    let after = contents(&mut fs);
    let log = fs.disk.log.borrow().clone();
    let (mut old, mut new) = (0, 0);
    for cut in 0..=log.len() {
        // Writes since the last flush may each have reached the disk or not.
        let safe = log[..cut].iter().rposition(|o| matches!(o, Op::Flush)).map_or(0, |i| i + 1);
        for lost in 0..=(cut - safe).min(6) {
            let mut disk = Mem::new(512);
            disk.data.copy_from_slice(&start);
            for (i, op) in log[..cut].iter().enumerate() {
                if let Op::Write(b, bytes) = op {
                    if i < safe || i + lost != cut {
                        apply(&mut disk.data, *b, bytes);
                    }
                }
            }
            let now = contents(&mut mount(disk).unwrap());
            if now == before { old += 1 } else if now == after { new += 1 } else { panic!("a mix after {cut} writes") }
        }
    }
    assert!(old > 30 && new >= 1, "{old} {new}");
}

#[test]
fn a_failing_disk_keeps_changes_held() {
    let mut fs = format(256);
    fs.write("a", b"old").unwrap();
    let id = fs.hold("work", ROOT).unwrap();
    fs.within(id, |fs| fs.write("a", b"new")).unwrap();
    *fs.disk.life.borrow_mut() = 0;
    assert_eq!(fs.accept(id, ROOT).unwrap_err().why, Error::Disk);
    assert_eq!(get(&mut fs, "a").unwrap(), b"old");
    *fs.disk.life.borrow_mut() = usize::MAX;
    assert_eq!(fs.accept(id, ROOT), Ok(1));
    assert_eq!(get(&mut fs, "a").unwrap(), b"new");
}
