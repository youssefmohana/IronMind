//! ChaCha20 (RFC 8439), the stream cipher of TLS 1.3 and WireGuard: only
//! additions, rotations and exclusive ors, so it needs no hardware floats.

/// Encrypt or decrypt `data` in place, the first block numbered `counter`.
pub fn chacha20(key: &[u8; 32], nonce: &[u8; 12], counter: u32, data: &mut [u8]) {
    let word = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    let mut start = [0x6170_7865, 0x3320_646e, 0x7962_2d32, 0x6b20_6574, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    for i in 0..8 {
        start[4 + i] = word(&key[4 * i..]);
    }
    for i in 0..3 {
        start[13 + i] = word(&nonce[4 * i..]);
    }
    for (n, chunk) in data.chunks_mut(64).enumerate() {
        start[12] = counter.wrapping_add(n as u32);
        let mut x = start;
        for _ in 0..10 {
            for [a, b, c, d] in [[0, 4, 8, 12], [1, 5, 9, 13], [2, 6, 10, 14], [3, 7, 11, 15]] {
                quarter(&mut x, a, b, c, d);
            }
            for [a, b, c, d] in [[0, 5, 10, 15], [1, 6, 11, 12], [2, 7, 8, 13], [3, 4, 9, 14]] {
                quarter(&mut x, a, b, c, d);
            }
        }
        for (i, byte) in chunk.iter_mut().enumerate() {
            *byte ^= (x[i / 4].wrapping_add(start[i / 4]) >> (8 * (i % 4))) as u8;
        }
    }
}

fn quarter(x: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
    x[a] = x[a].wrapping_add(x[b]);
    x[d] = (x[d] ^ x[a]).rotate_left(16);
    x[c] = x[c].wrapping_add(x[d]);
    x[b] = (x[b] ^ x[c]).rotate_left(12);
    x[a] = x[a].wrapping_add(x[b]);
    x[d] = (x[d] ^ x[a]).rotate_left(8);
    x[c] = x[c].wrapping_add(x[d]);
    x[b] = (x[b] ^ x[c]).rotate_left(7);
}

#[cfg(test)]
mod tests {
    use super::chacha20;

    #[test]
    fn matches_rfc_8439_block_test() {
        // Section 2.3.2: encrypting zeros gives the key stream of block 1.
        let key: [u8; 32] = core::array::from_fn(|i| i as u8);
        let nonce = [0, 0, 0, 9, 0, 0, 0, 0x4a, 0, 0, 0, 0];
        let mut block = [0u8; 64];
        chacha20(&key, &nonce, 1, &mut block);
        let expected = "10f1e7e4d13b5915500fdd1fa32071c4c7d1f4c733c068030422aa9ac3d46c4e\
                        d2826446079faa0914c2d705d98b02a2b5129cd1de164eb9cbd083e8a2503c4e";
        let got: String = block.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(got, expected);
        // Encrypting twice gives the input back.
        chacha20(&key, &nonce, 1, &mut block);
        assert_eq!(block, [0; 64]);
    }
}
