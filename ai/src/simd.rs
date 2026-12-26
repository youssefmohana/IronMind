//! Vector kernels, written in assembly.
//!
//! The UEFI target compiles Rust floating point to software routines, so that
//! kernel code never touches vector registers by accident. The hot loops are
//! therefore assembly. Both the UEFI and Windows targets use the Win64 calling
//! convention, so the same code is tested on the host.
//! The convention lets callees overwrite only xmm0-xmm5, so whatever uses more saves it.

use core::arch::{asm, global_asm};
use core::sync::atomic::{AtomicBool, Ordering};

global_asm!(
    r#"
.globl rustos_axpy_avx2
rustos_axpy_avx2:
    vbroadcastss ymm0, dword ptr [r9]
2:
    cmp r8, 16
    jb 3f
    vmovups ymm1, ymmword ptr [rdx]
    vmovups ymm2, ymmword ptr [rdx + 32]
    vfmadd213ps ymm1, ymm0, ymmword ptr [rcx]
    vfmadd213ps ymm2, ymm0, ymmword ptr [rcx + 32]
    vmovups ymmword ptr [rcx], ymm1
    vmovups ymmword ptr [rcx + 32], ymm2
    add rcx, 64
    add rdx, 64
    sub r8, 16
    jmp 2b
3:
    test r8, r8
    jz 4f
    vmovss xmm1, dword ptr [rdx]
    vfmadd213ss xmm1, xmm0, dword ptr [rcx]
    vmovss dword ptr [rcx], xmm1
    add rcx, 4
    add rdx, 4
    dec r8
    jmp 3b
4:
    vzeroupper
    ret

.globl rustos_axpy_sse
rustos_axpy_sse:
    movss xmm0, dword ptr [r9]
    shufps xmm0, xmm0, 0
2:
    cmp r8, 4
    jb 3f
    movups xmm1, xmmword ptr [rdx]
    movups xmm2, xmmword ptr [rcx]
    mulps xmm1, xmm0
    addps xmm1, xmm2
    movups xmmword ptr [rcx], xmm1
    add rcx, 16
    add rdx, 16
    sub r8, 4
    jmp 2b
3:
    test r8, r8
    jz 4f
    movss xmm1, dword ptr [rdx]
    mulss xmm1, xmm0
    addss xmm1, dword ptr [rcx]
    movss dword ptr [rcx], xmm1
    add rcx, 4
    add rdx, 4
    dec r8
    jmp 3b
4:
    ret
"#
);

// rcx: a `Tile`. The sums stay in 12 registers for all of k, two multiply-adds a cycle.
global_asm!(
    r#"
.globl rustos_tile_avx2
rustos_tile_avx2:
    push rbx
    push rsi
    push rdi
    sub rsp, 160
.irp i, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15
    vmovups xmmword ptr [rsp + 16 * (\i - 6)], xmm\i
.endr
    mov rax, [rcx]
    mov r8, [rcx + 8]
    mov r9, [rcx + 16]
    mov r10, [rcx + 24]
    mov r11, [rcx + 32]
    mov rbx, [rcx + 40]
    mov rdx, [rcx + 96]
    mov rsi, [rcx + 104]
    cmp qword ptr [rcx + 112], 0
    jne 1f
.irp i, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15
    vxorps xmm\i, xmm\i, xmm\i
.endr
    jmp 2f
1:
.irp i, 0, 1, 2, 3, 4, 5
    mov rdi, [rcx + 48 + 8 * \i]
    .if \i == 0
    vmovups ymm4, [rdi]
    vmovups ymm5, [rdi + 32]
    .elseif \i == 1
    vmovups ymm6, [rdi]
    vmovups ymm7, [rdi + 32]
    .elseif \i == 2
    vmovups ymm8, [rdi]
    vmovups ymm9, [rdi + 32]
    .elseif \i == 3
    vmovups ymm10, [rdi]
    vmovups ymm11, [rdi + 32]
    .elseif \i == 4
    vmovups ymm12, [rdi]
    vmovups ymm13, [rdi + 32]
    .else
    vmovups ymm14, [rdi]
    vmovups ymm15, [rdi + 32]
    .endif
.endr
2:
    xor edi, edi
    .balign 32
3:
    vmovups ymm0, [rdx]
    vmovups ymm1, [rdx + 32]
    vbroadcastss ymm2, dword ptr [rax + 4 * rdi]
    vbroadcastss ymm3, dword ptr [r8 + 4 * rdi]
    vfmadd231ps ymm4, ymm2, ymm0
    vfmadd231ps ymm5, ymm2, ymm1
    vfmadd231ps ymm6, ymm3, ymm0
    vfmadd231ps ymm7, ymm3, ymm1
    vbroadcastss ymm2, dword ptr [r9 + 4 * rdi]
    vbroadcastss ymm3, dword ptr [r10 + 4 * rdi]
    vfmadd231ps ymm8, ymm2, ymm0
    vfmadd231ps ymm9, ymm2, ymm1
    vfmadd231ps ymm10, ymm3, ymm0
    vfmadd231ps ymm11, ymm3, ymm1
    vbroadcastss ymm2, dword ptr [r11 + 4 * rdi]
    vbroadcastss ymm3, dword ptr [rbx + 4 * rdi]
    vfmadd231ps ymm12, ymm2, ymm0
    vfmadd231ps ymm13, ymm2, ymm1
    vfmadd231ps ymm14, ymm3, ymm0
    vfmadd231ps ymm15, ymm3, ymm1
    add rdx, 64
    inc rdi
    cmp rdi, rsi
    jb 3b
    mov rdi, [rcx + 48]
    vmovups [rdi], ymm4
    vmovups [rdi + 32], ymm5
    mov rdi, [rcx + 56]
    vmovups [rdi], ymm6
    vmovups [rdi + 32], ymm7
    mov rdi, [rcx + 64]
    vmovups [rdi], ymm8
    vmovups [rdi + 32], ymm9
    mov rdi, [rcx + 72]
    vmovups [rdi], ymm10
    vmovups [rdi + 32], ymm11
    mov rdi, [rcx + 80]
    vmovups [rdi], ymm12
    vmovups [rdi + 32], ymm13
    mov rdi, [rcx + 88]
    vmovups [rdi], ymm14
    vmovups [rdi + 32], ymm15
.irp i, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15
    vmovups xmm\i, xmmword ptr [rsp + 16 * (\i - 6)]
.endr
    vzeroupper
    add rsp, 160
    pop rdi
    pop rsi
    pop rbx
    ret
"#
);

// rcx: the first of r8 rows, rdx bytes apart, r9: out. Copies 16 values of each.
// Not `copy_from_slice`: without SSE, that is a call for every row.
global_asm!(
    r#"
.globl rustos_panel_avx2
rustos_panel_avx2:
    test r8, r8
    jz 3f
2:
    vmovups ymm0, ymmword ptr [rcx]
    vmovups ymm1, ymmword ptr [rcx + 32]
    vmovups ymmword ptr [r9], ymm0
    vmovups ymmword ptr [r9 + 32], ymm1
    add rcx, rdx
    add r9, 64
    dec r8
    jnz 2b
3:
    vzeroupper
    ret
"#
);

/// Rows and columns that `rustos_tile_avx2` works out at a time.
pub const TILE: (usize, usize) = (6, 16);

/// out[i][j] = sum over k of a[i][k] * b[k][j], with the fused steps of `axpy` in
/// the same order, so the results are the same to the bit.
#[repr(C)]
pub(crate) struct Tile {
    pub a: [*const f32; TILE.0],
    pub out: [*mut f32; TILE.0],
    /// The columns side by side, 16 values for each k.
    pub b: *const f32,
    /// How many k, not 0.
    pub depth: usize,
    /// Not 0 to add to what `out` holds.
    pub more: usize,
}

impl Tile {
    /// # Safety
    /// `avx2()`, `a` has `depth` values a row, `b` 16 times that, `out` 16 a row.
    pub unsafe fn run(&self) {
        rustos_tile_avx2(self);
    }
}

extern "win64" {
    pub(crate) fn rustos_panel_avx2(from: *const f32, apart: usize, rows: usize, out: *mut f32);
    fn rustos_tile_avx2(tile: *const Tile);
    fn rustos_axpy_avx2(dst: *mut f32, src: *const f32, n: usize, a: *const f32);
    fn rustos_axpy_sse(dst: *mut f32, src: *const f32, n: usize, a: *const f32);
}

static AVX2: AtomicBool = AtomicBool::new(false);

/// Use AVX2 if both the CPU and the OS support it. Call once at startup, after
/// the OS has enabled the wider registers. SSE is used until then.
pub fn detect() -> bool {
    let ok = avx2_usable();
    AVX2.store(ok, Ordering::Relaxed);
    ok
}

/// Whether `detect` found AVX2.
pub fn avx2() -> bool {
    AVX2.load(Ordering::Relaxed)
}

#[allow(unused_unsafe)] // __cpuid became a safe function in newer toolchains
fn avx2_usable() -> bool {
    use core::arch::x86_64::{__cpuid, __cpuid_count};
    // SAFETY: reads what the processor is; `xgetbv` exists where OSXSAVE is set.
    unsafe {
        if __cpuid(0).eax < 7 {
            return false;
        }
        let c = __cpuid(1).ecx;
        // F16C (half floats) comes with every AVX2 processor; the model engine uses it.
        let (fma, osxsave, avx, f16c) = (c >> 12 & 1, c >> 27 & 1, c >> 28 & 1, c >> 29 & 1);
        if fma & osxsave & avx & f16c == 0 {
            return false;
        }
        let xcr0: u32;
        asm!("xgetbv", in("ecx") 0, out("eax") xcr0, out("edx") _, options(nomem, nostack));
        xcr0 & 6 == 6 && __cpuid_count(7, 0).ebx >> 5 & 1 == 1
    }
}

/// dst += a * src
pub fn axpy(dst: &mut [f32], a: f32, src: &[f32]) {
    assert_eq!(dst.len(), src.len());
    // SAFETY: lengths match, and AVX2 is only set when it is usable.
    unsafe {
        if AVX2.load(Ordering::Relaxed) {
            rustos_axpy_avx2(dst.as_mut_ptr(), src.as_ptr(), dst.len(), &a);
        } else {
            rustos_axpy_sse(dst.as_mut_ptr(), src.as_ptr(), dst.len(), &a);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_kernels_match_scalar_at_every_length() {
        let kernels: &[unsafe extern "win64" fn(*mut f32, *const f32, usize, *const f32)] =
            if avx2_usable() { &[rustos_axpy_sse, rustos_axpy_avx2] } else { &[rustos_axpy_sse] };
        for k in kernels {
            for n in 0..70 {
                // Small integers are exact, so fused and separate rounding agree.
                let src: Vec<f32> = (0..n).map(|i| i as f32).collect();
                let mut dst = vec![1.0f32; n + 1];
                // SAFETY: both have at least `n` numbers.
                unsafe { k(dst.as_mut_ptr(), src.as_ptr(), n, &3.0) };
                for i in 0..n {
                    assert_eq!(dst[i], 1.0 + 3.0 * i as f32);
                }
                assert_eq!(dst[n], 1.0, "wrote past the end at n={n}");
            }
        }
    }
}
