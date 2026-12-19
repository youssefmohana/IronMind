//! Completing what is being typed.

use crate::{resolve, Item, COMMANDS};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

#[derive(Debug, Default, PartialEq)]
pub struct Completion {
    /// The line with as much added as is certain.
    pub line: String,
    /// What it could become, if there is more than one way.
    pub options: Vec<String>,
}

pub fn is_command(name: &str) -> bool {
    COMMANDS.iter().any(|c| c.name == name)
}

/// Complete the last word of `line`. `list` returns the items of a folder.
pub fn complete(line: &str, folder: &str, list: &mut dyn FnMut(&str) -> Vec<Item>) -> Completion {
    let start = line.rfind([' ', '|', ';', '&', '>', '<', '(', '=']).map_or(0, |i| i + 1);
    let (before, word) = line.split_at(start);
    let lead = before.trim_end();
    let command = lead.is_empty() || lead.ends_with(['|', ';', '&', '(']);
    let help = matches!(lead.rsplit([' ', '|', ';']).next(), Some("help" | "man" | "which" | "type" | "time"));

    let (stem, names): (&str, Vec<String>) = if (command || help) && !word.contains('/') {
        ("", COMMANDS.iter().filter(|c| c.name.starts_with(word)).map(|c| format!("{} ", c.name)).collect())
    } else {
        let split = word.rfind('/').map_or(0, |i| i + 1);
        let (stem, name) = word.split_at(split);
        let place = match stem.strip_prefix('~') {
            Some(rest) => resolve("/", rest.trim_start_matches('/')),
            None => resolve(folder, stem),
        };
        let only_folders = lead.ends_with("cd") || lead.ends_with("rmdir");
        let items = list(&place).into_iter().filter(|i| {
            i.name.starts_with(name) && (i.dir || !only_folders) && (!i.name.starts_with('.') || name.starts_with('.'))
        });
        let mut names: Vec<String> = items.map(|i| i.name + if i.dir { "/" } else { " " }).collect();
        names.sort();
        (stem, names)
    };
    let Some(first) = names.first() else { return Completion { line: line.into(), options: Vec::new() } };
    // What all of them start with.
    let mut common = first.as_str();
    for n in &names {
        let same = common.char_indices().zip(n.chars()).find(|((_, a), b)| a != b).map(|((i, _), _)| i);
        common = &common[..same.unwrap_or(common.len().min(n.len()))];
    }
    let common = if names.len() > 1 { common.trim_end() } else { common };
    // Names with spaces need quotes.
    let escaped = match common.strip_suffix(' ') {
        Some(name) if name.contains(' ') => name.replace(' ', "\\ ") + " ",
        None if common.contains(' ') => common.replace(' ', "\\ "),
        _ => common.into(),
    };
    Completion {
        line: format!("{before}{stem}{escaped}"),
        options: if names.len() > 1 { names.iter().map(|n| n.trim_end().into()).collect() } else { Vec::new() },
    }
}
