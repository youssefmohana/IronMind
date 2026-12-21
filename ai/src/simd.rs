//! Vector kernels, written in assembly.
//!
//! The UEFI target compiles Rust floating point to software routines, so that
//! kernel code never touches vector registers by accident. The hot loops are
//! therefore assembly. Both the UEFI and Windows targets use the Win64 calling
//! convention, so the same code is tested on the host.
//! Only xmm0-xmm5 are used: the convention lets callees overwrite those.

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

extern "win64" {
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
                unsafe { k(dst.as_mut_ptr(), src.as_ptr(), n, &3.0) };
                for i in 0..n {
                    assert_eq!(dst[i], 1.0 + 3.0 * i as f32);
                }
                assert_eq!(dst[n], 1.0, "wrote past the end at n={n}");
            }
        }
    }
}
