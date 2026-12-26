//! CRC-32 by folding with carry-less multiplication (PCLMULQDQ), 64 bytes a step:
//! several times faster than tables. The method and constants are zlib's
//! (crc32_simd.c, after Intel's "Fast CRC Computation Using PCLMULQDQ").

use core::arch::global_asm;
use core::sync::atomic::{AtomicU8, Ordering};

global_asm!(
    r#"
.balign 16
rustos_fs_k1k2: .quad 0x0154442bd4, 0x01c6e41596
rustos_fs_k3k4: .quad 0x01751997d0, 0x00ccaa009e
rustos_fs_k5k0: .quad 0x0163cd6124, 0x0000000000
rustos_fs_poly: .quad 0x01db710641, 0x01f7011641

// u32 rustos_fs_crc32_fold(const u8 *data rcx, usize len rdx, u32 state r8d)
// len is a multiple of 16 and at least 64. The state is the CRC register, as
// `Crc` keeps it. xmm6 to xmm8 belong to the caller in the win64 convention.
.globl rustos_fs_crc32_fold
rustos_fs_crc32_fold:
    sub rsp, 56
    movdqu [rsp], xmm6
    movdqu [rsp + 16], xmm7
    movdqu [rsp + 32], xmm8
    movdqu xmm1, [rcx]
    movdqu xmm2, [rcx + 16]
    movdqu xmm3, [rcx + 32]
    movdqu xmm4, [rcx + 48]
    movd xmm0, r8d
    pxor xmm1, xmm0
    movdqu xmm0, [rip + rustos_fs_k1k2]
    add rcx, 64
    sub rdx, 64
2:
    cmp rdx, 64
    jb 3f
    movdqa xmm5, xmm1
    movdqa xmm6, xmm2
    movdqa xmm7, xmm3
    movdqa xmm8, xmm4
    pclmulqdq xmm1, xmm0, 0x11
    pclmulqdq xmm2, xmm0, 0x11
    pclmulqdq xmm3, xmm0, 0x11
    pclmulqdq xmm4, xmm0, 0x11
    pclmulqdq xmm5, xmm0, 0x00
    pclmulqdq xmm6, xmm0, 0x00
    pclmulqdq xmm7, xmm0, 0x00
    pclmulqdq xmm8, xmm0, 0x00
    pxor xmm1, xmm5
    pxor xmm2, xmm6
    pxor xmm3, xmm7
    pxor xmm4, xmm8
    movdqu xmm5, [rcx]
    movdqu xmm6, [rcx + 16]
    movdqu xmm7, [rcx + 32]
    movdqu xmm8, [rcx + 48]
    pxor xmm1, xmm5
    pxor xmm2, xmm6
    pxor xmm3, xmm7
    pxor xmm4, xmm8
    add rcx, 64
    sub rdx, 64
    jmp 2b
3:
    // Four lanes into one.
    movdqu xmm0, [rip + rustos_fs_k3k4]
    movdqa xmm5, xmm1
    pclmulqdq xmm1, xmm0, 0x11
    pclmulqdq xmm5, xmm0, 0x00
    pxor xmm1, xmm2
    pxor xmm1, xmm5
    movdqa xmm5, xmm1
    pclmulqdq xmm1, xmm0, 0x11
    pclmulqdq xmm5, xmm0, 0x00
    pxor xmm1, xmm3
    pxor xmm1, xmm5
    movdqa xmm5, xmm1
    pclmulqdq xmm1, xmm0, 0x11
    pclmulqdq xmm5, xmm0, 0x00
    pxor xmm1, xmm4
    pxor xmm1, xmm5
4:
    // The last 16-byte blocks, one at a time.
    cmp rdx, 16
    jb 5f
    movdqu xmm2, [rcx]
    movdqa xmm5, xmm1
    pclmulqdq xmm1, xmm0, 0x11
    pclmulqdq xmm5, xmm0, 0x00
    pxor xmm1, xmm2
    pxor xmm1, xmm5
    add rcx, 16
    sub rdx, 16
    jmp 4b
5:
    // 128 bits to 64.
    movdqa xmm2, xmm1
    pclmulqdq xmm2, xmm0, 0x10
    pcmpeqd xmm3, xmm3
    psrlq xmm3, 32
    psrldq xmm1, 8
    pxor xmm1, xmm2
    movq xmm0, qword ptr [rip + rustos_fs_k5k0]
    movdqa xmm2, xmm1
    psrldq xmm2, 4
    pand xmm1, xmm3
    pclmulqdq xmm1, xmm0, 0x00
    pxor xmm1, xmm2
    // Barrett reduction to 32 bits.
    movdqu xmm0, [rip + rustos_fs_poly]
    movdqa xmm2, xmm1
    pand xmm2, xmm3
    pclmulqdq xmm2, xmm0, 0x10
    pand xmm2, xmm3
    pclmulqdq xmm2, xmm0, 0x00
    pxor xmm1, xmm2
    pshufd xmm1, xmm1, 0x01
    movd eax, xmm1
    movdqu xmm6, [rsp]
    movdqu xmm7, [rsp + 16]
    movdqu xmm8, [rsp + 32]
    add rsp, 56
    ret
"#
);

extern "win64" {
    fn rustos_fs_crc32_fold(data: *const u8, len: usize, state: u32) -> u32;
}

/// 0: not checked yet, 1: usable, 2: not.
static USABLE: AtomicU8 = AtomicU8::new(0);

#[allow(unused_unsafe)] // __cpuid became a safe function in newer toolchains
fn usable() -> bool {
    match USABLE.load(Ordering::Relaxed) {
        1 => true,
        2 => false,
        _ => {
            // PCLMULQDQ is bit 1 of ECX in leaf 1; SSE2 comes with every x86-64.
            // SAFETY: every 64-bit processor has `cpuid`.
            let yes = unsafe { core::arch::x86_64::__cpuid(1) }.ecx >> 1 & 1 == 1;
            USABLE.store(if yes { 1 } else { 2 }, Ordering::Relaxed);
            yes
        }
    }
}

/// Folds the longest start of `data` it can into the CRC register `state`.
/// Returns the new state and the bytes it took, which may be none.
pub fn fold(data: &[u8], state: u32) -> (u32, usize) {
    let len = data.len() & !15;
    if len < 64 || !usable() {
        return (state, 0);
    }
    // SAFETY: the processor has PCLMULQDQ, and `len` bytes of `data` are readable.
    (unsafe { rustos_fs_crc32_fold(data.as_ptr(), len, state) }, len)
}
