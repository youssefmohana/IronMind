//! Users and passwords. The list is in /etc/users, which only root may read:
//! one line per user, `name:uid:salt:hash`, with `-` for no password.
//!
//! While root has no password, shells start as root, as on a new machine. Once
//! it has one, they start as `guest`, and `su` asks for passwords.

use crate::{cpu, sched, storage};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use fs::{READ, ROOT, WRITE};

const FILE: &str = "/etc/users";
pub const GUEST: u16 = 65534;
/// Rounds of SHA-256 per password check, about 20 ms: slow to guess.
const ROUNDS: usize = 20_000;

#[derive(Clone)]
struct User {
    name: String,
    uid: u16,
    salt: String,
    hash: String,
}

fn defaults() -> Vec<User> {
    let none = || String::from("-");
    Vec::from([
        User { name: "root".into(), uid: ROOT, salt: none(), hash: none() },
        User { name: "guest".into(), uid: GUEST, salt: none(), hash: none() },
    ])
}

fn load() -> Vec<User> {
    let Ok(bytes) = storage::system_read(FILE) else { return defaults() };
    let text = String::from_utf8_lossy(&bytes);
    let users: Vec<User> = text
        .lines()
        .filter_map(|l| {
            let mut p = l.split(':');
            let (name, uid, salt, hash) = (p.next()?, p.next()?.parse().ok()?, p.next()?, p.next()?);
            Some(User { name: name.into(), uid, salt: salt.into(), hash: hash.into() })
        })
        .collect();
    // A damaged list must not lock root out, nor let anyone in as root.
    if users.iter().any(|u| u.uid == ROOT) {
        users
    } else {
        defaults()
    }
}

fn save(users: &[User]) -> Result<(), &'static str> {
    let text: String = users.iter().map(|u| format!("{}:{}:{}:{}\n", u.name, u.uid, u.salt, u.hash)).collect();
    storage::system_write(FILE, text.as_bytes())
}

fn stretch(salt: &str, password: &str) -> String {
    let mut h = String::new();
    for _ in 0..ROUNDS {
        let mut s = sh::Sha256::new();
        s.add(salt.as_bytes());
        s.add(h.as_bytes());
        s.add(password.as_bytes());
        h = s.finish();
    }
    h
}

fn new_salt() -> String {
    // shortcut: salt from the clock's low bits, unique but not secret; upgrade to RDRAND with the network.
    let mut s = sh::Sha256::new();
    for _ in 0..4 {
        s.add(&cpu::tsc().to_le_bytes());
    }
    s.finish()[..32].to_string()
}

/// Whether two strings are equal, in a time that does not depend on where they differ.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

/// Make the system folders and the users list, once a disk is there. Run at boot.
pub fn setup() {
    let remote = crate::session::REMOTE;
    sched::set_session_user(remote, GUEST);
    crate::session::set_user_name(remote, "guest");
    let made = [
        storage::system_folder("/etc", ROOT, READ),
        storage::system_folder("/home", ROOT, READ),
        storage::system_folder("/apps", ROOT, READ),
        // Shared places: anyone adds, only owners take away.
        storage::system_folder("/tmp", ROOT, READ | WRITE),
        storage::system_folder("/models", ROOT, READ | WRITE),
    ];
    if made.iter().any(|m| m.is_err()) {
        return; // no disk, or one that cannot be written: stay root, as before
    }
    // Disks from before users had /models as root's alone.
    let _ = storage::system_chmod("/tmp", READ | WRITE);
    let _ = storage::system_chmod("/models", READ | WRITE);
    if storage::system_read(FILE).is_err() {
        let _ = save(&defaults());
    }
    let start = start_user();
    let name = name(start);
    for n in (0..sched::SESSIONS).filter(|n| *n != remote) {
        sched::set_session_user(n, start);
        crate::session::set_user_name(n, &name);
    }
}

/// Who the shell of session `n` starts as. Other machines are never root here.
pub fn first_user(n: usize) -> u16 {
    if n == crate::session::REMOTE { GUEST } else { start_user() }
}

/// Who a new shell starts as.
pub fn start_user() -> u16 {
    if has_password("root") {
        GUEST
    } else {
        ROOT
    }
}

pub fn name(uid: u16) -> String {
    load().into_iter().find(|u| u.uid == uid).map_or_else(|| uid.to_string(), |u| u.name)
}

pub fn uid(name: &str) -> Option<u16> {
    load().into_iter().find(|u| u.name == name).map(|u| u.uid)
}

/// (uid, name) of everyone, for showing owners.
pub fn owners() -> Vec<(u16, String)> {
    load().into_iter().map(|u| (u.uid, u.name)).collect()
}

pub fn names() -> Vec<String> {
    load().into_iter().map(|u| u.name).collect()
}

pub fn home(uid: u16) -> String {
    match uid {
        ROOT => "/".into(),
        GUEST => "/tmp".into(),
        _ => format!("/home/{}", name(uid)),
    }
}

pub fn has_password(name: &str) -> bool {
    load().iter().any(|u| u.name == name && u.hash != "-")
}

pub fn check(name: &str, password: &str) -> bool {
    load().iter().any(|u| u.name == name && u.hash != "-" && same(&stretch(&u.salt, password), &u.hash))
}

fn valid(name: &str) -> bool {
    let b = name.as_bytes();
    (1..=32).contains(&b.len())
        && b[0].is_ascii_lowercase()
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_' || *c == b'-')
}

/// Add a user with a private home folder. Root only. Returns the uid.
pub fn add(name: &str) -> Result<u16, &'static str> {
    if sched::current_user() != ROOT {
        return Err("only root adds users");
    }
    if !valid(name) {
        return Err("a name is 1 to 32 small letters, digits, - and _, starting with a letter");
    }
    let mut users = load();
    if users.iter().any(|u| u.name == name) {
        return Err("that user exists already");
    }
    let uid = (1000..GUEST).find(|id| users.iter().all(|u| u.uid != *id)).ok_or("there are too many users")?;
    users.push(User { name: name.into(), uid, salt: "-".into(), hash: "-".into() });
    save(&users)?;
    storage::system_folder(&format!("/home/{name}"), uid, 0)?;
    Ok(uid)
}

/// Remove a user. Their files stay, still theirs by number. Root only.
pub fn remove(name: &str) -> Result<(), &'static str> {
    if sched::current_user() != ROOT {
        return Err("only root removes users");
    }
    if name == "root" || name == "guest" {
        return Err("root and guest always exist");
    }
    let mut users = load();
    let before = users.len();
    users.retain(|u| u.name != name);
    if users.len() == before {
        return Err("no such user");
    }
    save(&users)
}

/// Set a password. Root sets anyone's, others only their own (see `session`).
pub fn set_password(name: &str, password: &str) -> Result<(), &'static str> {
    let me = sched::current_user();
    let mut users = load();
    let user = users.iter_mut().find(|u| u.name == name).ok_or("no such user")?;
    if me != ROOT && me != user.uid {
        return Err("only root sets other users' passwords");
    }
    if password.len() < 6 {
        return Err("a password needs at least 6 characters");
    }
    user.salt = new_salt();
    user.hash = stretch(&user.salt, password);
    save(&users)
}
