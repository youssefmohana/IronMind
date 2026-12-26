//! Signed packages: a line that says what this is, the author's Ed25519 key, their
//! signature, and what they signed. `tools/iron-pack.py` makes them with OpenSSL.

use alloc::string::String;

pub const APP: &[u8; 16] = b"IronMind app  1\n";
pub const INDEX: &[u8; 16] = b"IronMind index1\n";
const HEAD: usize = 16 + 32 + 64;

/// The author's key and the content, if the author signed exactly this.
pub fn check<'a>(kind: &[u8; 16], data: &'a [u8]) -> Result<([u8; 32], &'a [u8]), &'static str> {
    let body = data.strip_prefix(kind).ok_or("not a package of the expected kind")?;
    let (key, body) = body.split_first_chunk::<32>().ok_or("the package is cut off")?;
    let (signature, content) = body.split_first_chunk::<64>().ok_or("the package is cut off")?;
    // The kind is signed too: an index must not pass for an app.
    let mut signed = alloc::vec::Vec::with_capacity(16 + content.len());
    signed.extend_from_slice(kind);
    signed.extend_from_slice(content);
    if !seal::verify(key, &signed, signature) {
        return Err("the signature is wrong: the package was changed, or is not from who it says");
    }
    Ok((*key, &data[HEAD..]))
}

/// A key as people compare it.
pub fn key_text(key: &[u8; 32]) -> String {
    use core::fmt::Write;
    key.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}
