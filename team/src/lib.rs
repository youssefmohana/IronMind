//! How IronMind machines find and trust each other, so that they can work as a
//! team of agents: signed greetings, encrypted requests, and the list of members.
//!
//! Nothing here touches the network. The kernel moves the bytes, and tests run on
//! the host. Machines of a team share one secret key. Who does not know it can
//! neither read requests nor make a machine do anything.
//!
//! The cryptography is HMAC-SHA256 throughout: as a signature, to derive keys, and
//! in counter mode as a cipher (encrypt, then sign).
//! shortcut: written here and not audited, and whoever learns the key can read
//! recorded traffic; use a TLS library before trusting it on the open internet.

#![cfg_attr(not(test), no_std)]
extern crate alloc;

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use sh::Sha256;

/// Where greetings go (UDP) and requests come in (TCP).
pub const PORT: u16 = 7770;
/// The longest command, and the longest part of an answer.
pub const MOST: usize = 16 << 10;
pub const NONCE: usize = 16;
const TAG: usize = 16;
/// Length and signature around each message.
const AROUND: usize = 4 + TAG;
/// A member that was not heard for this long is gone.
pub const GONE_MS: u64 = 4000;
/// More machines than this are not listed.
pub const MOST_MEMBERS: usize = 64;
const SHORTEST_KEY: usize = 16;
const LONGEST_NAME: usize = 24;

fn hmac(key: &[u8; 32], parts: &[&[u8]]) -> [u8; 32] {
    let pad = |with: u8| {
        let mut block = [with; 64];
        block.iter_mut().zip(key).for_each(|(b, k)| *b ^= k);
        block
    };
    let mut inner = Sha256::new();
    inner.add(&pad(0x36));
    parts.iter().for_each(|p| inner.add(p));
    let mut outer = Sha256::new();
    outer.add(&pad(0x5C));
    outer.add(&inner.digest());
    outer.digest()
}

/// Compare in a time that does not tell where the difference is.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

/// The secret of a team, made from its key text.
#[derive(Clone)]
pub struct Key([u8; 32]);

impl Key {
    pub fn new(text: &str) -> Result<Self, &'static str> {
        let text = text.trim();
        if text.len() < SHORTEST_KEY {
            return Err("a team key needs at least 16 characters, make one with: team new");
        }
        let mut sum = Sha256::new();
        sum.add(b"IronMind team key 1");
        sum.add(text.as_bytes());
        Ok(Key(sum.digest()))
    }
}

/// A name that is safe to show, and that `tell` can use: no spaces, and not one
/// of the words with a meaning of their own.
pub fn valid_name(name: &str) -> bool {
    (1..=LONGEST_NAME).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !["any", "all"].contains(&name)
}

/// One direction of a connection. Each message has its number in its signature, so
/// none can be left out, repeated or moved.
struct Way {
    cipher: [u8; 32],
    sign: [u8; 32],
    count: u64,
}

impl Way {
    fn new(secret: &[u8; 32], label: &[u8]) -> Self {
        Way { cipher: hmac(secret, &[label, b"cipher"]), sign: hmac(secret, &[label, b"sign"]), count: 0 }
    }
    fn scramble(&self, data: &mut [u8]) {
        for (i, block) in data.chunks_mut(32).enumerate() {
            let stream = hmac(&self.cipher, &[&self.count.to_le_bytes(), &(i as u64).to_le_bytes()]);
            block.iter_mut().zip(stream).for_each(|(b, s)| *b ^= s);
        }
    }
    fn tag(&self, sealed: &[u8]) -> [u8; 32] {
        hmac(&self.sign, &[&self.count.to_le_bytes(), sealed])
    }
}

/// What the machines say on a connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    /// Run this command.
    Run = 1,
    /// More of its output.
    Out = 2,
    /// Still working on it.
    Alive = 3,
    /// It has ended.
    End = 4,
}

/// An encrypted connection. The machine that is called sends a nonce first, the
/// caller answers with its own; the keys come from both, so nothing recorded from
/// an earlier connection is of any use.
pub struct Wire {
    send: Way,
    receive: Way,
}

impl Wire {
    pub fn new(key: &Key, called: &[u8; NONCE], caller: &[u8; NONCE], i_called: bool) -> Self {
        let secret = hmac(&key.0, &[b"wire", called, caller]);
        let (to, from) = (Way::new(&secret, b"request"), Way::new(&secret, b"answer"));
        if i_called { Wire { send: to, receive: from } } else { Wire { send: from, receive: to } }
    }

    /// Add a message to `out`. `text` is at most `MOST` bytes.
    pub fn seal(&mut self, kind: Kind, text: &[u8], out: &mut Vec<u8>) {
        debug_assert!(text.len() <= MOST);
        let start = out.len();
        out.extend_from_slice(&(text.len() as u32 + 1).to_le_bytes());
        out.push(kind as u8);
        out.extend_from_slice(text);
        self.send.scramble(&mut out[start + 4..]);
        let tag = self.send.tag(&out[start..]);
        out.extend_from_slice(&tag[..TAG]);
        self.send.count += 1;
    }

    /// Take the next message out of `from`, if all of it has arrived.
    pub fn open(&mut self, from: &mut Vec<u8>) -> Result<Option<(Kind, Vec<u8>)>, &'static str> {
        let Some(len) = from.first_chunk::<4>() else { return Ok(None) };
        let len = u32::from_le_bytes(*len) as usize;
        if !(1..=MOST + 1).contains(&len) {
            return Err("the other machine does not have this team's key");
        }
        if from.len() < len + AROUND {
            return Ok(None);
        }
        let tag = self.receive.tag(&from[..4 + len]);
        if !same(&tag[..TAG], &from[4 + len..len + AROUND]) {
            return Err("the other machine does not have this team's key");
        }
        let mut text = from[4..4 + len].to_vec();
        from.drain(..len + AROUND);
        self.receive.scramble(&mut text);
        self.receive.count += 1;
        let kind = match text.remove(0) {
            1 => Kind::Run,
            2 => Kind::Out,
            3 => Kind::Alive,
            4 => Kind::End,
            _ => return Err("the other machine speaks a newer version"),
        };
        Ok(Some((kind, text)))
    }
}

/// How a machine is doing, as it tells the others every second.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub name: String,
    pub cores: u16,
    /// Processor load now, in percent.
    pub load: u8,
    /// It is working for another machine.
    pub busy: bool,
    pub jobs: u16,
    /// Memory for AI jobs, in MB.
    pub free_mb: u32,
    pub total_mb: u32,
    /// The language model it can answer with, or nothing.
    pub model: String,
}

const MAGIC: &[u8; 4] = b"IMT1";

/// A signed greeting. `boot` is different after each start of a machine, and
/// `count` grows with each greeting.
pub fn greeting(key: &Key, id: [u8; 6], boot: u64, count: u64, s: &Status) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    out.extend_from_slice(&id);
    out.extend_from_slice(&boot.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&s.cores.to_le_bytes());
    out.extend_from_slice(&[s.load, s.busy as u8]);
    out.extend_from_slice(&s.jobs.to_le_bytes());
    out.extend_from_slice(&s.free_mb.to_le_bytes());
    out.extend_from_slice(&s.total_mb.to_le_bytes());
    for text in [&s.name, &s.model] {
        let text = &text.as_bytes()[..text.len().min(64)];
        out.push(text.len() as u8);
        out.extend_from_slice(text);
    }
    let tag = hmac(&key.0, &[b"greeting", &out]);
    out.extend_from_slice(&tag[..TAG]);
    out
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }
    fn text(&mut self) -> Option<String> {
        let len = self.array::<1>()?[0] as usize;
        let text = core::str::from_utf8(self.take(len)?).ok()?;
        text.bytes().all(|b| b.is_ascii_graphic()).then(|| text.to_string())
    }
}

type Heard = ([u8; 6], u64, u64, Status);

fn read_greeting(key: &Key, bytes: &[u8]) -> Option<Heard> {
    let (body, tag) = bytes.split_at_checked(bytes.len().checked_sub(TAG)?)?;
    if !body.starts_with(MAGIC) || !same(&hmac(&key.0, &[b"greeting", body])[..TAG], tag) {
        return None;
    }
    let mut r = Reader(&body[MAGIC.len()..]);
    let id = r.array()?;
    let (boot, count) = (u64::from_le_bytes(r.array()?), u64::from_le_bytes(r.array()?));
    let status = Status {
        cores: u16::from_le_bytes(r.array()?),
        load: r.array::<1>()?[0].min(100),
        busy: r.array::<1>()?[0] != 0,
        jobs: u16::from_le_bytes(r.array()?),
        free_mb: u32::from_le_bytes(r.array()?),
        total_mb: u32::from_le_bytes(r.array()?),
        name: r.text()?,
        model: r.text()?,
    };
    valid_name(&status.name).then_some((id, boot, count, status))
}

/// Another machine of the team.
#[derive(Clone, Debug)]
pub struct Member {
    pub id: [u8; 6],
    pub ip: [u8; 4],
    pub status: Status,
    boot: u64,
    count: u64,
    /// When it was last heard, in milliseconds.
    heard: u64,
}

/// The other machines of the team that are there now, by name.
#[derive(Default)]
pub struct Members(Vec<Member>);

impl Members {
    pub const fn new() -> Self {
        Members(Vec::new())
    }
    pub fn all(&self) -> &[Member] {
        &self.0
    }
    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// A packet came from `ip`. Returns the name of a machine that is new here.
    pub fn hear(&mut self, key: &Key, me: [u8; 6], bytes: &[u8], ip: [u8; 4], now: u64) -> Option<String> {
        let (id, boot, count, status) = read_greeting(key, bytes)?;
        if id == me {
            return None;
        }
        if let Some(m) = self.0.iter_mut().find(|m| m.id == id) {
            // An old greeting that someone sends again changes nothing.
            if m.boot != boot || count > m.count {
                *m = Member { id, ip, status, boot, count, heard: now };
            }
            return None;
        }
        if self.0.len() == MOST_MEMBERS {
            return None;
        }
        let name = status.name.clone();
        self.0.push(Member { id, ip, status, boot, count, heard: now });
        self.0.sort_by(|a, b| (&a.status.name, a.id).cmp(&(&b.status.name, b.id)));
        Some(name)
    }

    /// Forget machines that went away. Returns their names.
    pub fn forget(&mut self, now: u64) -> Vec<String> {
        let gone = |m: &Member| now.saturating_sub(m.heard) > GONE_MS;
        let names = self.0.iter().filter(|m| gone(m)).map(|m| m.status.name.clone()).collect();
        self.0.retain(|m| !gone(m));
        names
    }

    /// The machines that `who` means: a name, `any` for the one with the most time,
    /// or `all`.
    pub fn choose(&mut self, who: &str) -> Result<Vec<Member>, &'static str> {
        if self.0.is_empty() {
            return Err("no other machine of the team is here");
        }
        match who {
            "all" => Ok(self.0.clone()),
            "any" => {
                // Idle cores decide, among those that do not work for someone yet.
                let room = |m: &Member| (!m.status.busy, m.status.cores as u32 * (100 - m.status.load as u32), m.status.free_mb);
                let best = self.0.iter_mut().max_by_key(|m| room(m)).ok_or("no other machine of the team is here")?;
                let chosen = best.clone();
                // Until it greets again, the next request goes to another one.
                best.status.busy = true;
                Ok(Vec::from([chosen]))
            }
            name => Ok(Vec::from([self.0.iter().find(|m| m.status.name == name).ok_or("no such machine in the team, see: team")?.clone()])),
        }
    }

    /// A machine that can answer questions, one that is free if there is one.
    pub fn brain(&self) -> Option<&Member> {
        self.0.iter().filter(|m| !m.status.model.is_empty()).min_by_key(|m| (m.status.busy, m.status.load))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> Key {
        Key::new("correct horse battery").unwrap()
    }
    fn hex(b: &[u8]) -> String {
        b.iter().map(|b| format!("{b:02x}")).collect()
    }
    fn status(name: &str, cores: u16, load: u8) -> Status {
        Status { name: name.into(), cores, load, free_mb: 100, total_mb: 200, ..Status::default() }
    }
    fn wires() -> (Wire, Wire) {
        let (a, b) = ([1; NONCE], [2; NONCE]);
        (Wire::new(&key(), &a, &b, true), Wire::new(&key(), &a, &b, false))
    }

    #[test]
    fn hmac_matches_the_standard() {
        // RFC 4231, test case 1. The key is padded with zeros, as the standard says.
        let mut k = [0; 32];
        k[..20].fill(0x0B);
        assert_eq!(hex(&hmac(&k, &[b"Hi ", b"There"])), "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7");
    }

    #[test]
    fn messages_arrive_in_parts_and_in_both_directions() {
        let (mut caller, mut called) = wires();
        let mut line = Vec::new();
        caller.seal(Kind::Run, b"uname -a", &mut line);
        assert!(!line.windows(5).any(|w| w == b"uname"), "the command must not be readable");
        let mut arrived = Vec::new();
        for (i, b) in line.iter().enumerate() {
            arrived.push(*b);
            let got = called.open(&mut arrived).unwrap();
            assert_eq!(got.is_some(), i + 1 == line.len());
            if let Some(got) = got {
                assert_eq!(got, (Kind::Run, b"uname -a".to_vec()));
            }
        }
        let big = vec![7; MOST];
        let mut line = Vec::new();
        called.seal(Kind::Out, &big, &mut line);
        called.seal(Kind::End, b"", &mut line);
        assert_eq!(caller.open(&mut line).unwrap().unwrap(), (Kind::Out, big));
        assert_eq!(caller.open(&mut line).unwrap().unwrap(), (Kind::End, vec![]));
        assert!(line.is_empty());
    }

    #[test]
    fn changed_repeated_and_foreign_messages_are_refused() {
        let mut line = Vec::new();
        wires().0.seal(Kind::Run, b"rm -r /", &mut line);
        for i in 0..line.len() {
            let mut bad = line.clone();
            bad[i] ^= 1;
            // A longer length waits for more; nothing is ever accepted.
            assert!(!matches!(wires().1.open(&mut bad), Ok(Some(_))), "byte {i}");
        }
        let (_, mut called) = wires();
        let mut twice = [line.clone(), line.clone()].concat();
        assert!(called.open(&mut twice).unwrap().is_some());
        assert!(called.open(&mut twice).is_err(), "a repeated message");
        // Another connection, another key, and an answer sent back as a request.
        let other = Key::new("another team's key").unwrap();
        assert!(Wire::new(&key(), &[3; NONCE], &[2; NONCE], false).open(&mut line.clone()).is_err());
        assert!(Wire::new(&other, &[1; NONCE], &[2; NONCE], false).open(&mut line.clone()).is_err());
        assert!(wires().0.open(&mut line.clone()).is_err());
    }

    #[test]
    fn members_come_stay_and_go() {
        let (me, a, b) = ([0; 6], [1; 6], [2; 6]);
        let ip = [169, 254, 1, 1];
        let mut m = Members::new();
        let first = greeting(&key(), a, 5, 1, &status("iron-a", 4, 50));
        assert_eq!(m.hear(&key(), me, &first, ip, 0), Some("iron-a".into()));
        assert_eq!(m.hear(&key(), me, &greeting(&key(), a, 5, 2, &status("iron-a", 4, 60)), ip, 1000), None);
        assert_eq!(m.all()[0].status.load, 60);
        // An old greeting does not count, not even as a sign of life.
        m.hear(&key(), me, &first, ip, 3000);
        assert_eq!((m.all()[0].status.load, m.all()[0].heard), (60, 1000));
        // Its own greeting, one from another team, and broken ones.
        assert!(m.hear(&key(), b, &greeting(&key(), b, 1, 1, &status("iron-b", 1, 0)), ip, 0).is_none());
        let other = Key::new("another team's key").unwrap();
        assert!(m.hear(&key(), me, &greeting(&other, b, 1, 1, &status("iron-b", 1, 0)), ip, 0).is_none());
        for n in 0..first.len() {
            assert!(read_greeting(&key(), &first[..n]).is_none());
        }
        assert!(m.hear(&key(), me, &greeting(&key(), b, 1, 1, &status("two words", 1, 0)), ip, 0).is_none());
        assert_eq!(m.all().len(), 1);
        assert!(m.forget(1000 + GONE_MS).is_empty());
        assert_eq!(m.forget(1001 + GONE_MS), ["iron-a"]);
        assert!(m.choose("any").is_err());
    }

    #[test]
    fn work_goes_to_the_machine_with_the_most_room() {
        let mut m = Members::new();
        for (i, s) in [status("a", 1, 0), status("b", 8, 50), status("c", 8, 90)].iter().enumerate() {
            m.hear(&key(), [0; 6], &greeting(&key(), [i as u8 + 1; 6], 1, 1, s), [1; 4], 0);
        }
        let mut next = || m.choose("any").unwrap()[0].status.name.clone();
        // Each request counts at once, so three go to three machines.
        assert_eq!([next(), next(), next()], ["b", "a", "c"]);
        assert_eq!(m.choose("all").unwrap().len(), 3);
        assert_eq!(m.choose("c").unwrap()[0].status.name, "c");
        assert!(m.choose("d").is_err() && m.brain().is_none());
        let thinker = Status { model: "qwen.gguf".into(), ..status("d", 2, 99) };
        m.hear(&key(), [0; 6], &greeting(&key(), [9; 6], 1, 1, &thinker), [1; 4], 0);
        assert_eq!(m.brain().unwrap().status.name, "d");
    }

    #[test]
    fn short_keys_and_reserved_names_are_refused() {
        assert!(Key::new("too short").is_err());
        assert!(valid_name("iron-1a2b") && !valid_name("any") && !valid_name("all") && !valid_name("") && !valid_name("Iron"));
    }
}
