//! Reads tar archives (ustar, with the long names of GNU tar).

use alloc::string::String;
use alloc::vec::Vec;

pub struct Entry<'a> {
    /// From the archive's root, without "." or "..".
    pub path: String,
    pub dir: bool,
    pub data: &'a [u8],
}

const DAMAGED: &str = "the archive is damaged";

fn number(field: &[u8]) -> Result<usize, &'static str> {
    let text = field.split(|b| *b == 0 || *b == b' ').find(|p| !p.is_empty()).unwrap_or(b"0");
    text.iter().try_fold(0usize, |n, &b| (b'0'..=b'7').contains(&b).then(|| n.checked_mul(8)?.checked_add((b - b'0') as usize)).flatten()).ok_or(DAMAGED)
}

fn text(field: &[u8]) -> Result<&str, &'static str> {
    core::str::from_utf8(field.split(|b| *b == 0).next().unwrap_or(b"")).map_err(|_| "a name in the archive is not text")
}

/// The path, if it stays inside the folder where the archive is unpacked.
fn clean(path: &str) -> Result<String, &'static str> {
    if path.starts_with('/') || path.split('/').any(|p| p == "..") || path.contains(['\\', '\0']) {
        return Err("the archive wants to write outside of its folder");
    }
    Ok(path.split('/').filter(|p| !p.is_empty() && *p != ".").collect::<Vec<_>>().join("/"))
}

/// Everything in the archive, in its order. Links and devices are refused.
pub fn entries(mut data: &[u8]) -> Result<Vec<Entry<'_>>, &'static str> {
    let mut out = Vec::new();
    let mut long: Option<&str> = None;
    while let Some((head, rest)) = data.split_first_chunk::<512>() {
        if head.iter().all(|b| *b == 0) {
            return Ok(out);
        }
        let sum: usize = head.iter().enumerate().map(|(i, &b)| if (148..156).contains(&i) { 32 } else { b as usize }).sum();
        if number(&head[148..156])? != sum {
            return Err(DAMAGED);
        }
        let size = number(&head[124..136])?;
        let body = rest.get(..size).ok_or(DAMAGED)?;
        data = rest.get(size.next_multiple_of(512)..).unwrap_or(&[]);
        match head[156] {
            b'L' => long = Some(text(body)?),
            kind @ (0 | b'0' | b'5') => {
                let name = match long.take() {
                    Some(n) => String::from(n),
                    None if head[257..262] == *b"ustar" && head[345] != 0 => [text(&head[345..500])?, text(&head[..100])?].join("/"),
                    None => text(&head[..100])?.into(),
                };
                let dir = kind == b'5' || name.ends_with('/');
                let path = clean(&name)?;
                if !path.is_empty() {
                    out.push(Entry { path, dir, data: body });
                }
            }
            b'g' | b'x' => {} // comments and times
            _ => return Err("the archive has a link or a device, which IronMind does not unpack"),
        }
    }
    Ok(out)
}
