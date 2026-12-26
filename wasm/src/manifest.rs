//! `app.toml`: what an app is called and what it wants to be allowed. It understands
//! only the small part of TOML that this needs, and refuses what it does not know:
//! a right that is not understood must never pass in silence.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

/// What an app may be allowed. Showing cards needs no right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Right {
    /// Read a folder. What the app writes there waits for a yes.
    Files,
    /// Write there at once.
    Direct,
    /// Talk to `host:port`.
    Network,
    /// Ask the loaded model.
    Model,
}

impl Right {
    pub const ALL: [Right; 4] = [Right::Files, Right::Direct, Right::Network, Right::Model];

    /// Its name in the file.
    pub fn name(self) -> &'static str {
        match self {
            Right::Files => "files",
            Right::Direct => "files.direct",
            Right::Network => "network",
            Right::Model => "model",
        }
    }

    /// What the app would do, for the question.
    pub fn words(self, on: &str) -> String {
        match self {
            Right::Files => format!("read {on}; what it writes there waits for your yes"),
            Right::Direct => format!("change files in {on} AT ONCE, without asking"),
            Right::Network => format!("talk to {on} over the network"),
            Right::Model => "ask the language model".to_string(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    /// The file to run, next to the manifest.
    pub run: String,
    /// In bytes, or 0 if it does not say.
    pub memory: usize,
    /// (right, what for), as the file has them.
    pub wants: Vec<(Right, String)>,
    /// Its author's reasons, by the name of the right.
    pub why: Vec<(String, String)>,
}

enum Value {
    Text(String),
    List(Vec<String>),
    Yes(bool),
}

/// Not for a path that starts at "/" or leads out of the app's folder.
fn plain(name: &str) -> bool {
    !name.is_empty() && name.len() <= 40 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)) && !name.starts_with('.')
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Self, String> {
        if text.len() > 16 << 10 {
            return Err("app.toml is too long".into());
        }
        let mut m = Manifest::default();
        let mut section = "";
        for (n, line) in text.lines().enumerate() {
            let bad = |why: &str| format!("app.toml, line {}: {why}", n + 1);
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                section = name.trim();
                if !["can", "why"].contains(&section) {
                    return Err(bad("unknown section"));
                }
                continue;
            }
            let (key, rest) = line.split_once('=').ok_or_else(|| bad("expected name = value"))?;
            let (key, value) = (key.trim(), value(rest.trim()).map_err(&bad)?);
            match (section, key, value) {
                ("", "name", Value::Text(t)) if plain(&t) => m.name = t,
                ("", "version", Value::Text(t)) if plain(&t) => m.version = t,
                ("", "run", Value::Text(t)) if plain(&t) => m.run = t,
                ("", "memory", Value::Text(t)) => m.memory = size(&t).ok_or_else(|| bad("expected a size such as 16M"))?,
                ("can", "window", Value::Yes(_)) => {}
                ("can", "model", Value::Yes(yes)) => m.wants.extend(yes.then(|| (Right::Model, String::new()))),
                ("can", "files" | "files.direct" | "network", Value::List(l)) => {
                    let right = Right::ALL.into_iter().find(|r| r.name() == key).unwrap_or(Right::Files);
                    if right == Right::Network && !l.iter().all(|h| h.split_once(':').is_some_and(|(h, p)| !h.is_empty() && p.parse::<u16>().is_ok())) {
                        return Err(bad("expected \"host:port\""));
                    }
                    if right != Right::Network && !l.iter().all(|f| (f.starts_with('/') || f == "~" || f.starts_with("~/")) && !f.split('/').any(|p| p == "..")) {
                        return Err(bad("expected a folder from / or ~"));
                    }
                    m.wants.extend(l.into_iter().map(|on| (right, on)));
                }
                ("can", ..) => return Err(bad(&format!("IronMind does not know the right \"{key}\" as written here"))),
                ("why", k, Value::Text(t)) => m.why.push((k.into(), t)),
                _ => return Err(bad("unknown name or wrong kind of value")),
            }
        }
        for (what, value) in [("name", &m.name), ("version", &m.version), ("run", &m.run)] {
            if value.is_empty() {
                return Err(format!("app.toml lacks: {what}"));
            }
        }
        Ok(m)
    }

    /// The author's reason for a right.
    pub fn reason(&self, r: Right) -> &str {
        self.why.iter().find(|(k, _)| k == r.name()).map_or("", |(_, t)| t)
    }
}

/// "16M" or "512K" in bytes.
fn size(t: &str) -> Option<usize> {
    let (n, unit) = t.split_at(t.len().checked_sub(1).filter(|&i| t.is_char_boundary(i))?);
    let unit = match unit {
        "K" => 1 << 10,
        "M" => 1 << 20,
        "G" => 1 << 30,
        _ => return None,
    };
    n.parse::<usize>().ok()?.checked_mul(unit)
}

fn value(t: &str) -> Result<Value, &'static str> {
    let (value, rest) = if let Some(mut list) = t.strip_prefix('[') {
        let mut items = Vec::new();
        loop {
            list = list.trim_start();
            if let Some(rest) = list.strip_prefix(']') {
                break (Value::List(items), rest);
            }
            let (item, rest) = quoted(list)?;
            items.push(item);
            list = rest.trim_start();
            list = match list.strip_prefix(',') {
                Some(rest) => rest,
                None if list.starts_with(']') => list,
                None => return Err("expected , or ]"),
            };
        }
    } else if let Some(rest) = t.strip_prefix("true") {
        (Value::Yes(true), rest)
    } else if let Some(rest) = t.strip_prefix("false") {
        (Value::Yes(false), rest)
    } else {
        let (text, rest) = quoted(t)?;
        (Value::Text(text), rest)
    };
    let rest = rest.trim();
    if rest.is_empty() || rest.starts_with('#') { Ok(value) } else { Err("something follows the value") }
}

/// A "text" without escapes, and what follows it.
fn quoted(t: &str) -> Result<(String, &str), &'static str> {
    let (text, rest) = t.strip_prefix('"').and_then(|t| t.split_once('"')).ok_or("expected \"text\", true, false or a [list]")?;
    if text.contains('\\') || text.chars().any(char::is_control) {
        return Err("text here has no \\ and no special characters");
    }
    Ok((text.into(), rest))
}
