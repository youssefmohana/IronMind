//! Manage a IronMind disk image from the host.

use fs::{Disk, Error, Fs, BLOCK};
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};

const USAGE: &str = "\
usage: disk <image> <command>
    create <MB>            make a new, empty disk image
    ls [folder]            list files
    put <file> <path>      copy a file from this computer to the disk
    get <path> <file>      copy a file from the disk to this computer
    check                  read every file and verify its checksum";

struct Image(File, u64);

impl Image {
    fn at(&mut self, block: u64) -> fs::Result<&mut File> {
        self.0.seek(SeekFrom::Start(block * BLOCK as u64)).map_err(|_| Error::Disk)?;
        Ok(&mut self.0)
    }
}

impl Disk for Image {
    fn blocks(&self) -> u64 {
        self.1
    }
    fn read(&mut self, block: u64, buf: &mut [u8]) -> fs::Result<()> {
        self.at(block)?.read_exact(buf).map_err(|_| Error::Disk)
    }
    fn write(&mut self, block: u64, buf: &[u8]) -> fs::Result<()> {
        self.at(block)?.write_all(buf).map_err(|_| Error::Disk)
    }
    fn flush(&mut self) -> fs::Result<()> {
        self.0.sync_data().map_err(|_| Error::Disk)
    }
}

fn open(path: &str) -> Result<Fs<Image>, String> {
    let file = OpenOptions::new().read(true).write(true).open(path).map_err(|e| format!("{path}: {e}"))?;
    let blocks = file.metadata().map_err(|e| e.to_string())?.len() / BLOCK as u64;
    Fs::mount(Image(file, blocks)).map_err(|(_, e)| e.message().to_string())
}

fn check(fs: &mut Fs<Image>, dir: &str, count: &mut usize) -> Result<(), String> {
    for e in fs.list(dir).map_err(|e| e.message())? {
        let path = format!("{dir}/{}", e.name);
        if e.dir {
            check(fs, &path, count)?;
        } else {
            fs.read(&path, &mut vec![0; e.size as usize]).map_err(|e| format!("{path}: {}", e.message()))?;
            *count += 1;
        }
    }
    Ok(())
}

fn run(args: &[&str]) -> Result<(), String> {
    let fail = |e: Error| e.message().to_string();
    match args {
        [image, "create", mb] => {
            let mb: u64 = mb.parse().map_err(|_| "size must be a number of MB")?;
            // Never replaces an existing disk.
            let file = OpenOptions::new().read(true).write(true).create_new(true).open(image);
            let file = file.map_err(|e| format!("{image}: {e}"))?;
            file.set_len(mb << 20).map_err(|e| e.to_string())?;
            Fs::format(Image(file, (mb << 20) / BLOCK as u64)).map_err(|(_, e)| fail(e))?;
            println!("created {image}, {mb} MB");
        }
        [image, "ls"] => return run(&[image, "ls", "/"]),
        [image, "ls", dir] => {
            for e in open(image)?.list(dir).map_err(fail)? {
                println!("{:>12}  {}{}", if e.dir { String::new() } else { e.size.to_string() }, e.name, if e.dir { "/" } else { "" });
            }
        }
        [image, "put", file, path] => {
            let data = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
            let mut fs = open(image)?;
            // Make the folders on the way.
            for (i, _) in path.match_indices('/').filter(|(i, _)| *i > 0) {
                if fs.is_dir(&path[..i]).is_err() {
                    fs.make_dir(&path[..i]).map_err(fail)?;
                }
            }
            fs.write(path, &data).map_err(fail)?;
            println!("{path}: {} bytes", data.len());
        }
        [image, "get", path, file] => {
            let mut fs = open(image)?;
            let mut data = vec![0; fs.size(path).map_err(fail)? as usize];
            fs.read(path, &mut data).map_err(fail)?;
            std::fs::write(file, &data).map_err(|e| format!("{file}: {e}"))?;
        }
        [image, "check"] => {
            let (mut fs, mut count) = (open(image)?, 0);
            check(&mut fs, "", &mut count)?;
            println!("{count} files are intact");
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = run(&args.iter().map(String::as_str).collect::<Vec<_>>()) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
