//! ChaCha20 (RFC 8439), the stream cipher of TLS 1.3 and WireGuard: only
//! additions, rotations and exclusive ors, so it needs no hardware floats. Eight blocks
//! at once with AVX2 once `ai::simd::detect` has found it.

use core::arch::global_asm;

// Eight blocks at once: register i holds word i of all eight. Sixteen words fill
// all registers, so one waits on the stack wherever a rotation needs a spare.
global_asm!(
    r#"
.macro CHACHA_HALF a0, a1, a2, a3, b0, b1, b2, b3, c0, c1, c2, c3, d0, d1, d2, d3, mask, left, right
    vpaddd ymm\a0, ymm\a0, ymm\b0
    vpaddd ymm\a1, ymm\a1, ymm\b1
    vpaddd ymm\a2, ymm\a2, ymm\b2
    vpaddd ymm\a3, ymm\a3, ymm\b3
    vpxor ymm\d0, ymm\d0, ymm\a0
    vpxor ymm\d1, ymm\d1, ymm\a1
    vpxor ymm\d2, ymm\d2, ymm\a2
    vpxor ymm\d3, ymm\d3, ymm\a3
    vpshufb ymm\d0, ymm\d0, ymmword ptr [rip + \mask]
    vpshufb ymm\d1, ymm\d1, ymmword ptr [rip + \mask]
    vpshufb ymm\d2, ymm\d2, ymmword ptr [rip + \mask]
    vpshufb ymm\d3, ymm\d3, ymmword ptr [rip + \mask]
    vpaddd ymm\c0, ymm\c0, ymm\d0
    vpaddd ymm\c1, ymm\c1, ymm\d1
    vpaddd ymm\c2, ymm\c2, ymm\d2
    vpaddd ymm\c3, ymm\c3, ymm\d3
    vpxor ymm\b0, ymm\b0, ymm\c0
    vpxor ymm\b1, ymm\b1, ymm\c1
    vpxor ymm\b2, ymm\b2, ymm\c2
    vpxor ymm\b3, ymm\b3, ymm\c3
    vmovdqa ymmword ptr [rsp], ymm\c0
.irp b, \b0, \b1, \b2, \b3
    vpslld ymm\c0, ymm\b, \left
    vpsrld ymm\b, ymm\b, \right
    vpor ymm\b, ymm\b, ymm\c0
.endr
    vmovdqa ymm\c0, ymmword ptr [rsp]
.endm

.macro CHACHA_QUARTERS a0, a1, a2, a3, b0, b1, b2, b3, c0, c1, c2, c3, d0, d1, d2, d3
    CHACHA_HALF \a0, \a1, \a2, \a3, \b0, \b1, \b2, \b3, \c0, \c1, \c2, \c3, \d0, \d1, \d2, \d3, rustos_chacha_left16, 12, 20
    CHACHA_HALF \a0, \a1, \a2, \a3, \b0, \b1, \b2, \b3, \c0, \c1, \c2, \c3, \d0, \d1, \d2, \d3, rustos_chacha_left8, 7, 25
.endm

.macro CHACHA_PAIR i, j, at
    vperm2i128 ymm8, ymm\i, ymm\j, 0x20
    vperm2i128 ymm9, ymm\i, ymm\j, 0x31
    vpxor ymm8, ymm8, ymmword ptr [rdx + \at]
    vpxor ymm9, ymm9, ymmword ptr [rdx + \at + 256]
    vmovdqu ymmword ptr [rdx + \at], ymm8
    vmovdqu ymmword ptr [rdx + \at + 256], ymm9
.endm

// Words 0 to 7 of the eight blocks, turned into 32 bytes of each block at \at.
.macro CHACHA_WRITE at
    vpunpckldq ymm8, ymm0, ymm1
    vpunpckhdq ymm9, ymm0, ymm1
    vpunpckldq ymm10, ymm2, ymm3
    vpunpckhdq ymm11, ymm2, ymm3
    vpunpckldq ymm12, ymm4, ymm5
    vpunpckhdq ymm13, ymm4, ymm5
    vpunpckldq ymm14, ymm6, ymm7
    vpunpckhdq ymm15, ymm6, ymm7
    vpunpcklqdq ymm0, ymm8, ymm10
    vpunpckhqdq ymm1, ymm8, ymm10
    vpunpcklqdq ymm2, ymm9, ymm11
    vpunpckhqdq ymm3, ymm9, ymm11
    vpunpcklqdq ymm4, ymm12, ymm14
    vpunpckhqdq ymm5, ymm12, ymm14
    vpunpcklqdq ymm6, ymm13, ymm15
    vpunpckhqdq ymm7, ymm13, ymm15
    CHACHA_PAIR 0, 4, \at
    CHACHA_PAIR 1, 5, \at + 64
    CHACHA_PAIR 2, 6, \at + 128
    CHACHA_PAIR 3, 7, \at + 192
.endm

.balign 32
rustos_chacha_left16:
    .byte 2,3,0,1, 6,7,4,5, 10,11,8,9, 14,15,12,13, 2,3,0,1, 6,7,4,5, 10,11,8,9, 14,15,12,13
rustos_chacha_left8:
    .byte 3,0,1,2, 7,4,5,6, 11,8,9,10, 15,12,13,14, 3,0,1,2, 7,4,5,6, 11,8,9,10, 15,12,13,14
rustos_chacha_first:
    .long 0, 1, 2, 3, 4, 5, 6, 7
rustos_chacha_eight:
    .long 8, 8, 8, 8, 8, 8, 8, 8

// rcx: the 16 words of the first block, rdx: data, r8: how many times 512 bytes, not 0.
.globl rustos_chacha20_avx2
rustos_chacha20_avx2:
    push rbp
    mov rbp, rsp
    sub rsp, 992
    and rsp, -32
.irp i, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15
    vmovdqu xmmword ptr [rsp + 800 + 16 * (\i - 6)], xmm\i
.endr
.irp i, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15
    vpbroadcastd ymm\i, dword ptr [rcx + 4 * \i]
.endr
    vpaddd ymm12, ymm12, ymmword ptr [rip + rustos_chacha_first]
.irp i, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15
    vmovdqa ymmword ptr [rsp + 32 + 32 * \i], ymm\i
.endr
    jmp 3f
2:
.irp i, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15
    vmovdqa ymm\i, ymmword ptr [rsp + 32 + 32 * \i]
.endr
    vpaddd ymm12, ymm12, ymmword ptr [rip + rustos_chacha_eight]
    vmovdqa ymmword ptr [rsp + 32 + 32 * 12], ymm12
3:
    mov eax, 10
4:
    CHACHA_QUARTERS 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15
    CHACHA_QUARTERS 0, 1, 2, 3, 5, 6, 7, 4, 10, 11, 8, 9, 15, 12, 13, 14
    dec eax
    jnz 4b
.irp i, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15
    vpaddd ymm\i, ymm\i, ymmword ptr [rsp + 32 + 32 * \i]
.endr
.irp i, 8, 9, 10, 11, 12, 13, 14, 15
    vmovdqa ymmword ptr [rsp + 544 + 32 * (\i - 8)], ymm\i
.endr
    CHACHA_WRITE 0
.irp i, 0, 1, 2, 3, 4, 5, 6, 7
    vmovdqa ymm\i, ymmword ptr [rsp + 544 + 32 * \i]
.endr
    CHACHA_WRITE 32
    add rdx, 512
    dec r8
    jnz 2b
.irp i, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15
    vmovdqu xmm\i, xmmword ptr [rsp + 800 + 16 * (\i - 6)]
.endr
    vzeroupper
    mov rsp, rbp
    pop rbp
    ret
"#
);

extern "win64" {
    fn rustos_chacha20_avx2(start: *const u32, data: *mut u8, eights: usize);
}

/// What the assembly works on at a time: eight blocks.
const EIGHT: usize = 512;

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
    let (mut counter, mut data) = (counter, data);
    if ai::simd::avx2() && data.len() >= EIGHT {
        let (now, rest) = data.split_at_mut(data.len() / EIGHT * EIGHT);
        start[12] = counter;
        // SAFETY: `now` is that many times 512 bytes, and AVX2 is usable.
        unsafe { rustos_chacha20_avx2(start.as_ptr(), now.as_mut_ptr(), now.len() / EIGHT) };
        counter = counter.wrapping_add((now.len() / 64) as u32);
        data = rest;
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

    #[test]
    fn eight_blocks_at_a_time_give_the_same() {
        // One block at a time is the plain code, which the RFC's example checks.
        ai::simd::detect();
        let (key, nonce) = ([9; 32], [3; 12]);
        for len in [0, 1, 511, 512, 513, 1024, 5000] {
            for first in [0, 77, u32::MAX - 5] {
                let mut all: Vec<u8> = (0..len).map(|i| (i * 7) as u8).collect();
                let mut one = all.clone();
                chacha20(&key, &nonce, first, &mut all);
                for (i, block) in one.chunks_mut(64).enumerate() {
                    chacha20(&key, &nonce, first.wrapping_add(i as u32), block);
                }
                assert_eq!(all, one, "{len} bytes from block {first}");
            }
        }
    }
}
