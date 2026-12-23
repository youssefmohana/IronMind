//! Vector math for language models: AVX2 assembly, with plain Rust as fallback.
//!
//! Assembly because the kernel is compiled without hardware floating point (see
//! `ai::simd`). All results go through memory, since the kernel and the host
//! disagree on how functions return floats. Only xmm0-xmm5 are used,
//! except where a function saves the others.

use ai::{parallel::for_pieces, simd::avx2};
use alloc::{vec, vec::Vec};
use core::arch::global_asm;

/// Bytes of weights that one processor core takes at a time.
const SHARE: usize = 48 << 10;

/// Weights and activations are 8-bit, in blocks of this many with one scale each.
pub const BLOCK: usize = 32;

global_asm!(
    r#"
.balign 32
rustos_llm_abs:   .fill 8, 4, 0x7fffffff
rustos_llm_127:   .fill 8, 4, 0x42fe0000
rustos_llm_order: .long 0, 4, 1, 5, 2, 6, 3, 7
rustos_llm_hi:    .fill 8, 4, 0x42b00000
rustos_llm_lo:    .fill 8, 4, 0xc2ae0000
rustos_llm_log2e: .fill 8, 4, 0x3fb8aa3b
rustos_llm_ln2a:  .fill 8, 4, 0x3f318000
rustos_llm_ln2b:  .fill 8, 4, 0xb95e8083
rustos_llm_c6:    .fill 8, 4, 0x3ab60b61
rustos_llm_c5:    .fill 8, 4, 0x3c088889
rustos_llm_c4:    .fill 8, 4, 0x3d2aaaab
rustos_llm_c3:    .fill 8, 4, 0x3e2aaaab
rustos_llm_c2:    .fill 8, 4, 0x3f000000
rustos_llm_one:   .fill 8, 4, 0x3f800000
rustos_llm_bias:  .fill 8, 4, 127
rustos_llm_nib:    .fill 32, 1, 0x0f
rustos_llm_three:  .fill 32, 1, 0x03
rustos_llm_x30:    .fill 32, 1, 0x30
rustos_llm_up:     .long 4, 4, 4, 4, 2, 2, 2, 2
rustos_llm_down:   .long 0, 0, 0, 0, 2, 2, 2, 2
rustos_llm_halves: .byte 0, 1, 4, 5, 8, 9, 12, 13, 2, 3, 6, 7, 10, 11, 14, 15
                   .fill 16, 1, 0
rustos_llm_x10:    .fill 32, 1, 0x10
rustos_llm_bits:   .quad 0x8040201008040201, 0x8040201008040201, 0x8040201008040201, 0x8040201008040201
rustos_llm_spread: .fill 8, 1, 0
                   .fill 8, 1, 1
                   .fill 8, 1, 2
                   .fill 8, 1, 3
rustos_llm_ones8:  .fill 32, 1, 1
rustos_llm_ones16: .fill 16, 2, 1

# Register \to = the products of one block of weights and x, as 8 sums.
# Uses ymm1 and ymm2. The target may be ymm1.
.macro LLM_BLOCK to, at
    vmovdqu ymm1, ymmword ptr [r8 + rsi + \at]
    vmovdqu ymm2, ymmword ptr [rax + \at]
    vpsignb ymm2, ymm2, ymm1
    vpabsb ymm\to, ymm1
    vpmaddubsw ymm\to, ymm\to, ymm2
    vpmaddwd ymm\to, ymm\to, ymm5
.endm

# rcx: pointer to MatVec
.globl rustos_llm_matvec
rustos_llm_matvec:
    push rbx
    push rsi
    mov rax, [rcx]
    mov rdx, [rcx + 8]
    mov r8, [rcx + 16]
    mov r9, [rcx + 24]
    mov r10, [rcx + 32]
    mov r11, [rcx + 40]
    mov rcx, [rcx + 48]
    vpcmpeqw ymm5, ymm5, ymm5
    vpsrlw ymm5, ymm5, 15
2:
    test rcx, rcx
    jz 5f
    vxorps xmm0, xmm0, xmm0
    xor ebx, ebx
    xor esi, esi
    sub r11, 4
    jl 7f
    # Four blocks at a time: add up in integers, then scale the four sums.
6:
    LLM_BLOCK 3, 0
    LLM_BLOCK 1, 32
    vphaddd ymm3, ymm3, ymm1
    LLM_BLOCK 4, 64
    LLM_BLOCK 1, 96
    vphaddd ymm4, ymm4, ymm1
    vphaddd ymm3, ymm3, ymm4
    vextracti128 xmm4, ymm3, 1
    vpaddd xmm3, xmm3, xmm4
    vcvtdq2ps xmm3, xmm3
    vmovups xmm4, xmmword ptr [rdx + rbx * 4]
    vmulps xmm4, xmm4, xmmword ptr [r9 + rbx * 4]
    vfmadd231ps xmm0, xmm3, xmm4
    sub rax, -128
    sub rsi, -128
    add rbx, 4
    cmp rbx, r11
    jle 6b
7:
    add r11, 4
3:
    cmp rbx, r11
    jae 4f
    vmovdqu ymm1, ymmword ptr [r8 + rsi]
    vmovdqu ymm2, ymmword ptr [rax]
    vpsignb ymm3, ymm1, ymm1
    vpsignb ymm2, ymm2, ymm1
    vpmaddubsw ymm3, ymm3, ymm2
    vpmaddwd ymm3, ymm3, ymm5
    vcvtdq2ps ymm3, ymm3
    vmovss xmm4, dword ptr [rdx + rbx * 4]
    vmulss xmm4, xmm4, dword ptr [r9 + rbx * 4]
    vbroadcastss ymm4, xmm4
    vfmadd231ps ymm0, ymm3, ymm4
    add rax, 32
    add rsi, 32
    inc rbx
    jmp 3b
4:
    vextractf128 xmm1, ymm0, 1
    vaddps xmm0, xmm0, xmm1
    vhaddps xmm0, xmm0, xmm0
    vhaddps xmm0, xmm0, xmm0
    vmovss dword ptr [r10], xmm0
    add r10, 4
    lea rdx, [rdx + r11 * 4]
    dec rcx
    jmp 2b
5:
    vzeroupper
    pop rsi
    pop rbx
    ret

# rcx: source f32, rdx: output i8, r8: output scales, r9: blocks
.globl rustos_llm_quantize
rustos_llm_quantize:
2:
    test r9, r9
    jz 5f
    vmovups ymm0, ymmword ptr [rcx]
    vmovups ymm1, ymmword ptr [rcx + 32]
    vmovups ymm2, ymmword ptr [rcx + 64]
    vmovups ymm3, ymmword ptr [rcx + 96]
    vandps ymm4, ymm0, ymmword ptr [rip + rustos_llm_abs]
    vandps ymm5, ymm1, ymmword ptr [rip + rustos_llm_abs]
    vmaxps ymm4, ymm4, ymm5
    vandps ymm5, ymm2, ymmword ptr [rip + rustos_llm_abs]
    vmaxps ymm4, ymm4, ymm5
    vandps ymm5, ymm3, ymmword ptr [rip + rustos_llm_abs]
    vmaxps ymm4, ymm4, ymm5
    vextractf128 xmm5, ymm4, 1
    vmaxps xmm4, xmm4, xmm5
    vmovhlps xmm5, xmm4, xmm4
    vmaxps xmm4, xmm4, xmm5
    vshufps xmm5, xmm4, xmm4, 1
    vmaxss xmm4, xmm4, xmm5
    vdivss xmm5, xmm4, dword ptr [rip + rustos_llm_127]
    vmovss dword ptr [r8], xmm5
    vxorps xmm5, xmm5, xmm5
    vucomiss xmm4, xmm5
    je 3f
    vmovss xmm5, dword ptr [rip + rustos_llm_127]
    vdivss xmm5, xmm5, xmm4
3:
    vbroadcastss ymm5, xmm5
    vmulps ymm0, ymm0, ymm5
    vmulps ymm1, ymm1, ymm5
    vmulps ymm2, ymm2, ymm5
    vmulps ymm3, ymm3, ymm5
    vcvtps2dq ymm0, ymm0
    vcvtps2dq ymm1, ymm1
    vcvtps2dq ymm2, ymm2
    vcvtps2dq ymm3, ymm3
    vpackssdw ymm0, ymm0, ymm1
    vpackssdw ymm2, ymm2, ymm3
    vpacksswb ymm0, ymm0, ymm2
    vmovdqu ymm1, ymmword ptr [rip + rustos_llm_order]
    vpermd ymm0, ymm1, ymm0
    vmovdqu ymmword ptr [rdx], ymm0
    add rcx, 128
    add rdx, 32
    add r8, 4
    dec r9
    jmp 2b
5:
    vzeroupper
    ret

# rcx: a, rdx: b, r8: length (multiple of 8), r9: result
.globl rustos_llm_dot
rustos_llm_dot:
    vxorps xmm0, xmm0, xmm0
2:
    test r8, r8
    jz 3f
    vmovups ymm1, ymmword ptr [rcx]
    vfmadd231ps ymm0, ymm1, ymmword ptr [rdx]
    add rcx, 32
    add rdx, 32
    sub r8, 8
    jmp 2b
3:
    vextractf128 xmm1, ymm0, 1
    vaddps xmm0, xmm0, xmm1
    vhaddps xmm0, xmm0, xmm0
    vhaddps xmm0, xmm0, xmm0
    vmovss dword ptr [r9], xmm0
    vzeroupper
    ret

# rcx: target, rdx: source, r8: length (multiple of 8), r9: factor
# target = target * source * factor
.globl rustos_llm_mul
rustos_llm_mul:
    vbroadcastss ymm0, dword ptr [r9]
2:
    test r8, r8
    jz 3f
    vmulps ymm1, ymm0, ymmword ptr [rcx]
    vmulps ymm1, ymm1, ymmword ptr [rdx]
    vmovups ymmword ptr [rcx], ymm1
    add rcx, 32
    add rdx, 32
    sub r8, 8
    jmp 2b
3:
    vzeroupper
    ret

# ymm0 = exp(ymm0), using ymm1 and ymm2
.macro LLM_EXP
    vminps ymm0, ymm0, ymmword ptr [rip + rustos_llm_hi]
    vmaxps ymm0, ymm0, ymmword ptr [rip + rustos_llm_lo]
    vmulps ymm1, ymm0, ymmword ptr [rip + rustos_llm_log2e]
    vroundps ymm1, ymm1, 0
    vfnmadd231ps ymm0, ymm1, ymmword ptr [rip + rustos_llm_ln2a]
    vfnmadd231ps ymm0, ymm1, ymmword ptr [rip + rustos_llm_ln2b]
    vmovups ymm2, ymmword ptr [rip + rustos_llm_c6]
    vfmadd213ps ymm2, ymm0, ymmword ptr [rip + rustos_llm_c5]
    vfmadd213ps ymm2, ymm0, ymmword ptr [rip + rustos_llm_c4]
    vfmadd213ps ymm2, ymm0, ymmword ptr [rip + rustos_llm_c3]
    vfmadd213ps ymm2, ymm0, ymmword ptr [rip + rustos_llm_c2]
    vfmadd213ps ymm2, ymm0, ymmword ptr [rip + rustos_llm_one]
    vfmadd213ps ymm2, ymm0, ymmword ptr [rip + rustos_llm_one]
    vcvtps2dq ymm1, ymm1
    vpaddd ymm1, ymm1, ymmword ptr [rip + rustos_llm_bias]
    vpslld ymm1, ymm1, 23
    vmulps ymm0, ymm2, ymm1
.endm

# rcx: values, rdx: length (multiple of 8)
.globl rustos_llm_exp
rustos_llm_exp:
2:
    test rdx, rdx
    jz 3f
    vmovups ymm0, ymmword ptr [rcx]
    LLM_EXP
    vmovups ymmword ptr [rcx], ymm0
    add rcx, 32
    sub rdx, 8
    jmp 2b
3:
    vzeroupper
    ret

# rcx: values, rdx: length (multiple of 8, at least 8), r8: out. The largest value.
.globl rustos_llm_max
rustos_llm_max:
    vmovups ymm0, ymmword ptr [rcx]
2:
    add rcx, 32
    sub rdx, 8
    jz 3f
    vmaxps ymm0, ymm0, ymmword ptr [rcx]
    jmp 2b
3:
    vextractf128 xmm1, ymm0, 1
    vmaxps xmm0, xmm0, xmm1
    vshufps xmm1, xmm0, xmm0, 0x4E
    vmaxps xmm0, xmm0, xmm1
    vshufps xmm1, xmm0, xmm0, 0xB1
    vmaxps xmm0, xmm0, xmm1
    vmovss dword ptr [r8], xmm0
    vzeroupper
    ret

# The products below take up to 8 vectors x at once: weights are read and unpacked
# once for all of them, 8 blocks at a time into ymm0-ymm7, two registers for each
# pair of blocks A, B (one of them in each lane). Row r's sums for vector j are at
# rsp + 32 * j until the row ends.
.macro LLM_ENTER
    push rbp
    mov rbp, rsp
    push rbx
    push rsi
    push rdi
    push r12
    push r13
    push r14
    push r15
    sub rsp, 424
    and rsp, -32
.irp i, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15
    vmovups xmmword ptr [rsp + 256 + 16 * (\i - 6)], xmm\i
.endr
    mov rdi, rcx
.endm

.macro LLM_LEAVE
.irp i, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15
    vmovups xmm\i, xmmword ptr [rsp + 256 + 16 * (\i - 6)]
.endr
    vzeroupper
    lea rsp, [rbp - 56]
    pop r15
    pop r14
    pop r13
    pop r12
    pop rdi
    pop rsi
    pop rbx
    pop rbp
    ret
.endm

.macro LLM_ROW_START
    vxorps xmm0, xmm0, xmm0
.irp i, 0, 1, 2, 3, 4, 5, 6, 7
    vmovaps ymmword ptr [rsp + 32 * \i], ymm0
.endr
    xor ebx, ebx
.endm

# Start with the first vector: at rsi, its sums at rax, r12 vectors to go.
.macro LLM_FIRST
    mov rsi, [rdi + 32]
    mov r12, [rdi + 40]
    mov rax, rsp
.endm

.macro LLM_NEXT label
    add rsi, 32
    add rax, 32
    dec r12
    jnz \label
.endm

# xmm0 = the sum of the 8 sums at rax
.macro LLM_ROW_SUM
    vmovaps ymm0, ymmword ptr [rax]
    vextractf128 xmm1, ymm0, 1
    vaddps xmm0, xmm0, xmm1
    vhaddps xmm0, xmm0, xmm0
    vhaddps xmm0, xmm0, xmm0
.endm

# Registers \u, \v = values 0-15 and 16-31 of pair \k, 4 bits each from r8, and a
# fifth from r9 unless that is 0. Uses ymm15.
.macro LLM_UNPACK4 u, v, k
    vmovdqu ymm\u, ymmword ptr [r8 + 32 * \k]
    vpsrlw ymm\v, ymm\u, 4
    vpand ymm\u, ymm\u, ymmword ptr [rip + rustos_llm_nib]
    vpand ymm\v, ymm\v, ymmword ptr [rip + rustos_llm_nib]
    test r9, r9
    jz 1f
    # Bit i of the word becomes 16 in byte i.
    vpbroadcastd ymm15, dword ptr [r9 + rbx * 4 + 8 * \k]
    vpshufb ymm15, ymm15, ymmword ptr [rip + rustos_llm_spread]
    vpand ymm15, ymm15, ymmword ptr [rip + rustos_llm_bits]
    vpcmpeqb ymm15, ymm15, ymmword ptr [rip + rustos_llm_bits]
    vpand ymm15, ymm15, ymmword ptr [rip + rustos_llm_x10]
    vpor ymm\u, ymm\u, ymm15
    vpbroadcastd ymm15, dword ptr [r9 + rbx * 4 + 8 * \k + 4]
    vpshufb ymm15, ymm15, ymmword ptr [rip + rustos_llm_spread]
    vpand ymm15, ymm15, ymmword ptr [rip + rustos_llm_bits]
    vpcmpeqb ymm15, ymm15, ymmword ptr [rip + rustos_llm_bits]
    vpand ymm15, ymm15, ymmword ptr [rip + rustos_llm_x10]
    vpor ymm\v, ymm\v, ymm15
1:
.endm

# The same for 2-bit values: 16 bytes per pair, byte j holding value j of A, of B,
# value 16 + j of A, of B, two bits each from the lowest.
.macro LLM_UNPACK2 u, v, k
    vbroadcasti128 ymm15, xmmword ptr [r8 + 16 * \k]
    vpsrlw ymm\u, ymm15, 2
    vpblendd ymm\u, ymm15, ymm\u, 0xF0
    vpsrlw ymm\v, ymm15, 4
    vpsrlw ymm15, ymm15, 6
    vpblendd ymm\v, ymm\v, ymm15, 0xF0
    vpand ymm\u, ymm\u, ymmword ptr [rip + rustos_llm_three]
    vpand ymm\v, ymm\v, ymmword ptr [rip + rustos_llm_three]
.endm

# Register \to = the products of a pair's values in \u, \v and x at r15, as 8 sums.
.macro LLM_PAIR to, u, v, k
    vpmaddubsw ymm14, ymm\u, ymmword ptr [r15 + 64 * \k]
    vpmaddubsw ymm15, ymm\v, ymmword ptr [r15 + 64 * \k + 32]
    vpaddw ymm14, ymm14, ymm15
    vpmaddwd ymm\to, ymm14, ymmword ptr [rip + rustos_llm_ones16]
.endm

# Register \to = the 8 sums of a pair of blocks: unpacked values in \u and \v, x at
# r15 + \at, scales in ymm8, of which \pick takes this pair's.
.macro LLM_PAIR6 to, u, v, pick, at
    vpmaddubsw ymm14, ymm\u, ymmword ptr [r15 + \at]
    vpmaddubsw ymm15, ymm\v, ymmword ptr [r15 + \at + 32]
    vpaddw ymm14, ymm14, ymm15
    vpshufd ymm15, ymm8, \pick
    vpmaddwd ymm\to, ymm14, ymm15
.endm

# rcx: pointer to MatVec6. Q6_K weights times several vectors. A row is whole groups of 8 blocks = 256 values.
# q is 4 bits at r8 laid out as for LLM_UNPACK4 and 2 more at r9, 16 bytes per pair of
# blocks: byte j holds the top bits of value j of A, of B, value 16 + j of A, of B.
# The unpacked values are interleaved, two of the first 16 and two of the last, so
# that one product with (scale, scale) pairs serves both halves of a block. The sums
# are of scale * q * x; 32 * scale * x comes off at the end from the sums of x.
.globl rustos_llm_matvec6
rustos_llm_matvec6:
    LLM_ENTER
    mov r8, [rdi]
    mov r9, [rdi + 8]
    mov r13, [rdi + 16]
    mov rdx, [rdi + 24]
    mov r11, [rdi + 48]
    mov rcx, [rdi + 56]
    xor r10d, r10d
2:
    LLM_ROW_START
3:
.irp k, 0, 1, 2, 3
    vbroadcasti128 ymm15, xmmword ptr [r9 + 16 * \k]
    vpsllvd ymm13, ymm15, ymmword ptr [rip + rustos_llm_up]
    vpsrlvd ymm14, ymm15, ymmword ptr [rip + rustos_llm_down]
    vpand ymm13, ymm13, ymmword ptr [rip + rustos_llm_x30]
    vpand ymm14, ymm14, ymmword ptr [rip + rustos_llm_x30]
    vmovdqu ymm12, ymmword ptr [r8 + 32 * \k]
    vpand ymm15, ymm12, ymmword ptr [rip + rustos_llm_nib]
    vpsrlw ymm12, ymm12, 4
    vpand ymm12, ymm12, ymmword ptr [rip + rustos_llm_nib]
    vpor ymm13, ymm13, ymm15
    vpor ymm14, ymm14, ymm12
  .if \k == 0
    vpunpcklwd ymm0, ymm13, ymm14
    vpunpckhwd ymm1, ymm13, ymm14
  .elseif \k == 1
    vpunpcklwd ymm2, ymm13, ymm14
    vpunpckhwd ymm3, ymm13, ymm14
  .elseif \k == 2
    vpunpcklwd ymm4, ymm13, ymm14
    vpunpckhwd ymm5, ymm13, ymm14
  .else
    vpunpcklwd ymm6, ymm13, ymm14
    vpunpckhwd ymm7, ymm13, ymm14
  .endif
.endr
    # The 16 scales, those of blocks 0 2 4 6, then of 1 3 5 7.
    vmovdqu xmm8, xmmword ptr [r13]
    vpshufb xmm8, xmm8, xmmword ptr [rip + rustos_llm_halves]
    vpmovsxbw ymm8, xmm8
    vbroadcastss ymm9, dword ptr [rdx]
    LLM_FIRST
4:
    # One vector: 8 sums in the order 0 2 4 6 1 3 5 7, each at most
    # 4 * 63 * 127 per word before the scales.
    mov r15, rbx
    shl r15, 5
    add r15, [rsi]
    LLM_PAIR6 10, 0, 1, 0x00, 0
    LLM_PAIR6 11, 2, 3, 0x55, 64
    vphaddd ymm10, ymm10, ymm11
    LLM_PAIR6 11, 4, 5, 0xAA, 128
    LLM_PAIR6 12, 6, 7, 0xFF, 192
    vphaddd ymm11, ymm11, ymm12
    vphaddd ymm10, ymm10, ymm11
    mov r14, [rsi + 16]
    vpmaddwd ymm11, ymm8, ymmword ptr [r14 + rbx * 4]
    vpslld ymm11, ymm11, 5
    vpsubd ymm10, ymm10, ymm11
    vcvtdq2ps ymm10, ymm10
    vmulps ymm10, ymm10, ymm9
    mov r14, [rsi + 8]
    vmovaps ymm11, ymmword ptr [rax]
    vfmadd231ps ymm11, ymm10, ymmword ptr [r14 + rbx * 4]
    vmovaps ymmword ptr [rax], ymm11
    LLM_NEXT 4b
    add r8, 128
    add r9, 64
    add r13, 16
    add rdx, 4
    add rbx, 8
    cmp rbx, r11
    jb 3b
    LLM_FIRST
5:
    LLM_ROW_SUM
    mov r14, [rsi + 24]
    vmovss dword ptr [r14 + r10 * 4], xmm0
    LLM_NEXT 5b
    inc r10
    cmp r10, rcx
    jb 2b
    LLM_LEAVE

# rcx: values in pairs of blocks, as rustos_llm_pair gives them, rdx: blocks (a
# multiple of 8), r8: out, the same interleaved as rustos_llm_matvec6 has its
# weights, r9: out, the sum of each 16 values (i16), in the order of its scales.
.globl rustos_llm_interleave
rustos_llm_interleave:
2:
    sub rdx, 8
    jb 5f
.irp k, 0, 1, 2, 3
    vmovdqu ymm1, ymmword ptr [rcx + 64 * \k]
    vmovdqu ymm2, ymmword ptr [rcx + 64 * \k + 32]
    vpunpcklwd ymm3, ymm1, ymm2
    vpunpckhwd ymm4, ymm1, ymm2
    vmovdqu ymmword ptr [r8 + 64 * \k], ymm3
    vmovdqu ymmword ptr [r8 + 64 * \k + 32], ymm4
    vmovdqu ymm3, ymmword ptr [rip + rustos_llm_ones8]
    vpmaddubsw ymm1, ymm3, ymm1
    vpmaddubsw ymm2, ymm3, ymm2
    vpmaddwd ymm1, ymm1, ymmword ptr [rip + rustos_llm_ones16]
    vpmaddwd ymm2, ymm2, ymmword ptr [rip + rustos_llm_ones16]
    vphaddd ymm1, ymm1, ymm2
  .if \k == 0
    vmovdqa ymm0, ymm1
  .elseif \k == 1
    vphaddd ymm0, ymm0, ymm1
  .elseif \k == 2
    vmovdqa ymm5, ymm1
  .else
    vphaddd ymm5, ymm5, ymm1
  .endif
.endr
    vpackssdw ymm0, ymm0, ymm5
    vmovdqu ymmword ptr [r9], ymm0
    add rcx, 256
    add r8, 256
    add r9, 32
    jmp 2b
5:
    vzeroupper
    ret

# rcx: pointer to MatVec4. Blocks per row: a multiple of 4. \unpack reads a pair
# of blocks, whose values take \eight bytes per 8 blocks and \four per 4.
.macro LLM_MATVEC unpack, eight, four
    LLM_ENTER
    mov r8, [rdi]
    mov r9, [rdi + 8]
    mov rdx, [rdi + 16]
    mov r14, [rdi + 24]
    mov r11, [rdi + 48]
    mov rcx, [rdi + 56]
    mov r13, [rdi + 80]
    xor r10d, r10d
2:
    LLM_ROW_START
3:
    lea r15, [rbx + 8]
    cmp r15, r11
    ja 5f
    \unpack 0, 1, 0
    \unpack 2, 3, 1
    \unpack 4, 5, 2
    \unpack 6, 7, 3
    test r14, r14
    jnz 4f
    # Without offsets, the factors are half floats.
    vcvtph2ps ymm8, xmmword ptr [rdx + rbx * 2]
    jmp 6f
4:
    # Q4_K's levels and mins (bytes, in slot order) times the factors d and dmin
    # these 8 blocks share at r13.
    vpmovzxbd ymm8, qword ptr [rdx + rbx]
    vcvtdq2ps ymm8, ymm8
    vbroadcastss ymm9, dword ptr [r13]
    vmulps ymm8, ymm8, ymm9
    vpmovzxbd ymm9, qword ptr [r14 + rbx]
    vcvtdq2ps ymm9, ymm9
    vbroadcastss ymm10, dword ptr [r13 + 4]
    vmulps ymm9, ymm9, ymm10
    add r13, 8
6:
    LLM_FIRST
7:
    # One vector: 8 sums in the order 0 2 4 6 1 3 5 7.
    mov r15, rbx
    shl r15, 5
    add r15, [rsi]
    LLM_PAIR 10, 0, 1, 0
    LLM_PAIR 11, 2, 3, 1
    vphaddd ymm10, ymm10, ymm11
    LLM_PAIR 11, 4, 5, 2
    LLM_PAIR 12, 6, 7, 3
    vphaddd ymm11, ymm11, ymm12
    vphaddd ymm10, ymm10, ymm11
    mov r15, [rsi + 16]
    vmovdqu ymm11, ymmword ptr [r15 + rbx * 4]
    test r14, r14
    jnz 8f
    # factor * (sum * times[0] - sum of x * times[1])
    vpbroadcastd ymm12, dword ptr [rdi + 64]
    vpmulld ymm10, ymm10, ymm12
    vpbroadcastd ymm12, dword ptr [rdi + 68]
    vpmulld ymm11, ymm11, ymm12
    vpsubd ymm10, ymm10, ymm11
    vcvtdq2ps ymm10, ymm10
    vmulps ymm10, ymm10, ymm8
    jmp 9f
8:
    # factor * sum - offset * sum of x
    vcvtdq2ps ymm10, ymm10
    vmulps ymm10, ymm10, ymm8
    vcvtdq2ps ymm11, ymm11
    vmulps ymm11, ymm11, ymm9
    vsubps ymm10, ymm10, ymm11
9:
    mov r15, [rsi + 8]
    vmovaps ymm11, ymmword ptr [rax]
    vfmadd231ps ymm11, ymm10, ymmword ptr [r15 + rbx * 4]
    vmovaps ymmword ptr [rax], ymm11
    LLM_NEXT 7b
    add r8, \eight
    add rbx, 8
    jmp 3b
5:
    # Four blocks left, their sums in the order 0 2 1 3. Not in Q4_K, which has
    # whole groups of 8 blocks: the caller checked.
    cmp rbx, r11
    jae 12f
    \unpack 0, 1, 0
    \unpack 2, 3, 1
    vcvtph2ps xmm8, qword ptr [rdx + rbx * 2]
    LLM_FIRST
11:
    mov r15, rbx
    shl r15, 5
    add r15, [rsi]
    LLM_PAIR 10, 0, 1, 0
    LLM_PAIR 11, 2, 3, 1
    vphaddd ymm10, ymm10, ymm11
    vphaddd ymm10, ymm10, ymm10
    vpermq ymm10, ymm10, 0x08
    mov r15, [rsi + 16]
    vmovdqu xmm11, xmmword ptr [r15 + rbx * 4]
    vpbroadcastd xmm12, dword ptr [rdi + 64]
    vpmulld xmm10, xmm10, xmm12
    vpbroadcastd xmm12, dword ptr [rdi + 68]
    vpmulld xmm11, xmm11, xmm12
    vpsubd xmm10, xmm10, xmm11
    vcvtdq2ps xmm10, xmm10
    vmulps xmm10, xmm10, xmm8
    mov r15, [rsi + 8]
    # The upper half of ymm10 is 0 here.
    vmulps xmm10, xmm10, xmmword ptr [r15 + rbx * 4]
    vaddps ymm10, ymm10, ymmword ptr [rax]
    vmovaps ymmword ptr [rax], ymm10
    LLM_NEXT 11b
    add r8, \four
12:
    LLM_FIRST
13:
    LLM_ROW_SUM
    mov r15, [rsi + 24]
    cmp qword ptr [rdi + 72], 0
    je 14f
    vaddss xmm0, xmm0, dword ptr [r15 + r10 * 4]
14:
    vmovss dword ptr [r15 + r10 * 4], xmm0
    LLM_NEXT 13b
    test r14, r14
    jz 15f
    add rdx, r11
    add r14, r11
    jmp 16f
15:
    lea rdx, [rdx + r11 * 2]
16:
    test r9, r9
    jz 17f
    lea r9, [r9 + r11 * 4]
17:
    inc r10
    cmp r10, rcx
    jb 2b
    LLM_LEAVE
.endm

.globl rustos_llm_matvec4
rustos_llm_matvec4:
    LLM_MATVEC LLM_UNPACK4, 128, 64

# The same for 2-bit values, laid out as LLM_UNPACK2 reads them.
.globl rustos_llm_matvec2
rustos_llm_matvec2:
    LLM_MATVEC LLM_UNPACK2, 64, 32

# rcx: 8-bit values, rdx: blocks (even), r8: out in pairs of blocks A, B: values
# 0-15 of A, of B, then 16-31 of A, of B. r9: out, the sum of each block (i32).
.globl rustos_llm_pair
rustos_llm_pair:
2:
    cmp rdx, 2
    jb 5f
    vmovdqu ymm1, ymmword ptr [rcx]
    vmovdqu ymm2, ymmword ptr [rcx + 32]
    vperm2i128 ymm3, ymm1, ymm2, 0x20
    vperm2i128 ymm4, ymm1, ymm2, 0x31
    vmovdqu ymmword ptr [r8], ymm3
    vmovdqu ymmword ptr [r8 + 32], ymm4
    vmovdqu ymm0, ymmword ptr [rip + rustos_llm_ones8]
    vpmaddubsw ymm1, ymm0, ymm1
    vpmaddubsw ymm2, ymm0, ymm2
    vpmaddwd ymm1, ymm1, ymmword ptr [rip + rustos_llm_ones16]
    vpmaddwd ymm2, ymm2, ymmword ptr [rip + rustos_llm_ones16]
    vphaddd ymm1, ymm1, ymm2
    vphaddd ymm1, ymm1, ymm1
    vextracti128 xmm2, ymm1, 1
    vpaddd xmm1, xmm1, xmm2
    vmovq qword ptr [r9], xmm1
    add rcx, 64
    add r8, 64
    add r9, 8
    sub rdx, 2
    jmp 2b
5:
    vzeroupper
    ret

# rcx: Rows. out[i] = the dot product of a and row i, for `count` rows of n.
.globl rustos_llm_dots
rustos_llm_dots:
    mov rax, [rcx]
    mov rdx, [rcx + 8]
    mov r8, [rcx + 16]
    mov r9, [rcx + 24]
    mov r10, [rcx + 32]
2:
    test r9, r9
    jz 5f
    vxorps xmm0, xmm0, xmm0
    xor r11, r11
3:
    cmp r11, r8
    jae 4f
    vmovups ymm1, ymmword ptr [rax + r11 * 4]
    vfmadd231ps ymm0, ymm1, ymmword ptr [rdx + r11 * 4]
    add r11, 8
    jmp 3b
4:
    vextractf128 xmm1, ymm0, 1
    vaddps xmm0, xmm0, xmm1
    vhaddps xmm0, xmm0, xmm0
    vhaddps xmm0, xmm0, xmm0
    vmovss dword ptr [r10], xmm0
    lea rdx, [rdx + r8 * 4]
    add r10, 4
    dec r9
    jmp 2b
5:
    vzeroupper
    ret

# rcx: Rows. out += a[i] * row i, for `count` rows of n, in that order.
.globl rustos_llm_mix
rustos_llm_mix:
    push rsi
    mov rax, [rcx]
    mov rdx, [rcx + 8]
    mov r8, [rcx + 16]
    mov r9, [rcx + 24]
    mov r10, [rcx + 32]
    xor r11, r11
2:
    cmp r11, r8
    jae 5f
    vmovups ymm0, ymmword ptr [r10 + r11 * 4]
    lea rcx, [rdx + r11 * 4]
    xor rsi, rsi
3:
    cmp rsi, r9
    jae 4f
    vbroadcastss ymm1, dword ptr [rax + rsi * 4]
    vfmadd231ps ymm0, ymm1, ymmword ptr [rcx]
    lea rcx, [rcx + r8 * 4]
    inc rsi
    jmp 3b
4:
    vmovups ymmword ptr [r10 + r11 * 4], ymm0
    add r11, 8
    jmp 2b
5:
    pop rsi
    vzeroupper
    ret

# rcx: values, rdx: length (multiple of 8), r8: factor. x = x * factor
.globl rustos_llm_scale
rustos_llm_scale:
    vbroadcastss ymm0, dword ptr [r8]
2:
    test rdx, rdx
    jz 3f
    vmulps ymm1, ymm0, ymmword ptr [rcx]
    vmovups ymmword ptr [rcx], ymm1
    add rcx, 32
    sub rdx, 8
    jmp 2b
3:
    vzeroupper
    ret

# rcx: values, rdx: length (multiple of 8), r8: shift then factor, r9: out
# x = exp((x - shift) * factor), and the sum of the new values.
.globl rustos_llm_shifted_exp
rustos_llm_shifted_exp:
    vbroadcastss ymm4, dword ptr [r8]
    vbroadcastss ymm5, dword ptr [r8 + 4]
    vxorps xmm3, xmm3, xmm3
2:
    test rdx, rdx
    jz 3f
    vmovups ymm0, ymmword ptr [rcx]
    vsubps ymm0, ymm0, ymm4
    vmulps ymm0, ymm0, ymm5
    LLM_EXP
    vmovups ymmword ptr [rcx], ymm0
    vaddps ymm3, ymm3, ymm0
    add rcx, 32
    sub rdx, 8
    jmp 2b
3:
    vextractf128 xmm1, ymm3, 1
    vaddps xmm0, xmm3, xmm1
    vhaddps xmm0, xmm0, xmm0
    vhaddps xmm0, xmm0, xmm0
    vmovss dword ptr [r9], xmm0
    vzeroupper
    ret

# rcx: values, rdx: length (multiple of 8). x = x / (1 + exp(-x))
.globl rustos_llm_silu
rustos_llm_silu:
2:
    test rdx, rdx
    jz 3f
    vmovups ymm4, ymmword ptr [rcx]
    vxorps xmm0, xmm0, xmm0
    vsubps ymm0, ymm0, ymm4
    LLM_EXP
    vaddps ymm0, ymm0, ymmword ptr [rip + rustos_llm_one]
    vdivps ymm0, ymm4, ymm0
    vmovups ymmword ptr [rcx], ymm0
    add rcx, 32
    sub rdx, 8
    jmp 2b
3:
    vzeroupper
    ret

# rcx: a, rdx: b, r8: cosines then sines, r9: length (multiple of 8)
# Rotates each pair (a, b).
.globl rustos_llm_rotate
rustos_llm_rotate:
    lea r10, [r8 + r9 * 4]
2:
    test r9, r9
    jz 3f
    vmovups ymm0, ymmword ptr [rcx]
    vmovups ymm1, ymmword ptr [rdx]
    vmovups ymm2, ymmword ptr [r8]
    vmovups ymm3, ymmword ptr [r10]
    vmulps ymm4, ymm0, ymm2
    vfnmadd231ps ymm4, ymm1, ymm3
    vmulps ymm5, ymm1, ymm2
    vfmadd231ps ymm5, ymm0, ymm3
    vmovups ymmword ptr [rcx], ymm4
    vmovups ymmword ptr [rdx], ymm5
    add rcx, 32
    add rdx, 32
    add r8, 32
    add r10, 32
    sub r9, 8
    jmp 2b
3:
    vzeroupper
    ret
"#
);

#[repr(C)]
struct MatVec {
    weights: *const i8,
    weight_scales: *const f32,
    x: *const i8,
    x_scales: *const f32,
    out: *mut f32,
    blocks: usize,
    rows: usize,
}

/// Most vectors that the products with packed weights take at once.
const VECTORS: usize = 8;

/// One of the vectors, from a `Quantized`, and where its results go. `S`: the type
/// of its sums, `sums` or `halves`.
#[repr(C)]
#[derive(Clone, Copy)]
struct Vector<S> {
    x: *const i8,
    scales: *const f32,
    sums: *const S,
    out: *mut f32,
}

/// Arguments of `rustos_llm_matvec4` and `rustos_llm_matvec2`, for `Packed` weights.
#[repr(C)]
struct MatVec4 {
    nibbles: *const u8,
    /// Null for 4-bit weights.
    high: *const u32,
    /// Half floats if there are no offsets, else Q4_K's levels (bytes).
    factors: *const u8,
    /// Q4_K's mins (bytes), or null if the weights are factor * (q * times[0] - times[1]).
    offsets: *const u8,
    vectors: *const Vector<i32>,
    /// 1 to `VECTORS`.
    count: usize,
    blocks: usize,
    /// Not 0.
    rows: usize,
    times: [i32; 2],
    /// Nonzero: add to `out` instead of writing it.
    add: u64,
    /// With offsets: d and dmin per 8 blocks.
    supers: *const f32,
}

/// Arguments of `rustos_llm_matvec6`, for `Six` weights.
#[repr(C)]
struct MatVec6 {
    nibbles: *const u8,
    high: *const u8,
    scales: *const i8,
    factors: *const f32,
    vectors: *const Vector<i16>,
    /// 1 to `VECTORS`.
    count: usize,
    blocks: usize,
    /// Not 0.
    rows: usize,
}

/// `count` rows of `n` values, one after another, and a vector to use with them.
#[repr(C)]
struct Rows {
    a: *const f32,
    rows: *const f32,
    n: usize,
    count: usize,
    out: *mut f32,
}

extern "win64" {
    fn rustos_llm_matvec(args: *const MatVec);
    fn rustos_llm_quantize(src: *const f32, out: *mut i8, scales: *mut f32, blocks: usize);
    fn rustos_llm_dot(a: *const f32, b: *const f32, n: usize, out: *mut f32);
    fn rustos_llm_mul(dst: *mut f32, src: *const f32, n: usize, factor: *const f32);
    #[cfg(test)]
    fn rustos_llm_exp(x: *mut f32, n: usize);
    fn rustos_llm_max(x: *const f32, n: usize, out: *mut f32);
    fn rustos_llm_scale(x: *mut f32, n: usize, factor: *const f32);
    fn rustos_llm_dots(rows: *const Rows);
    fn rustos_llm_mix(rows: *const Rows);
    fn rustos_llm_matvec4(args: *const MatVec4);
    fn rustos_llm_matvec2(args: *const MatVec4);
    fn rustos_llm_matvec6(args: *const MatVec6);
    fn rustos_llm_pair(data: *const i8, blocks: usize, paired: *mut i8, sums: *mut i32);
    fn rustos_llm_interleave(paired: *const i8, blocks: usize, out: *mut i8, sums: *mut i16);
    fn rustos_llm_shifted_exp(x: *mut f32, n: usize, shift_factor: *const f32, sum: *mut f32);
    fn rustos_llm_silu(x: *mut f32, n: usize);
    fn rustos_llm_rotate(a: *mut f32, b: *mut f32, cos_sin: *const f32, n: usize);
}

/// A vector of 8-bit values. The length is a multiple of `BLOCK`.
pub struct Quantized {
    data: Vec<i8>,
    scales: Vec<f32>,
    /// Values in use.
    len: usize,
    /// For packed weights, if the blocks are a multiple of 4: the values in pairs
    /// of blocks A, B (0-15 of A, of B, then 16-31 of A, of B), and each block's
    /// scale and sum of values in `slot` order.
    paired: Vec<i8>,
    ordered: Vec<f32>,
    sums: Vec<i32>,
    /// For `Six` weights, if the blocks are a multiple of 8: `paired` and the sums of
    /// 16 values as `rustos_llm_interleave` gives them.
    interleaved: Vec<i8>,
    halves: Vec<i16>,
}

impl Quantized {
    /// Room for vectors of up to `len` values.
    pub fn new(len: usize) -> Self {
        let blocks = len / BLOCK;
        Quantized {
            data: vec![0; len],
            scales: vec![0.0; blocks],
            len: 0,
            paired: vec![0; len],
            ordered: vec![0.0; blocks],
            sums: vec![0; blocks],
            interleaved: vec![0; len],
            halves: vec![0; blocks * 2],
        }
    }

    pub fn set(&mut self, src: &[f32]) {
        self.set_with(src, avx2());
    }

    fn set_with(&mut self, src: &[f32], fast: bool) {
        assert!(src.len() % BLOCK == 0 && src.len() <= self.data.len());
        let blocks = src.len() / BLOCK;
        self.len = src.len();
        if fast {
            // SAFETY: both outputs have room for every block of `src`.
            unsafe { rustos_llm_quantize(src.as_ptr(), self.data.as_mut_ptr(), self.scales.as_mut_ptr(), blocks) };
        } else {
            for (b, block) in src.chunks_exact(BLOCK).enumerate() {
                let max = block.iter().fold(0.0f32, |m, v| m.max(libm::fabsf(*v)));
                self.scales[b] = max / 127.0;
                let inverse = if max == 0.0 { 0.0 } else { 127.0 / max };
                for (q, v) in self.data[b * BLOCK..].iter_mut().zip(block) {
                    *q = libm::rintf(v * inverse) as i8;
                }
            }
        }
        if blocks % 4 != 0 {
            return; // packed weights need whole groups of 4 blocks
        }
        if fast {
            // SAFETY: `paired` has room for all values, `sums` for all blocks, and `blocks` is even.
            unsafe { rustos_llm_pair(self.data.as_ptr(), blocks, self.paired.as_mut_ptr(), self.sums.as_mut_ptr()) };
            if blocks % 8 == 0 {
                // SAFETY: `interleaved` has room for all values, `halves` for two sums a block.
                unsafe { rustos_llm_interleave(self.paired.as_ptr(), blocks, self.interleaved.as_mut_ptr(), self.halves.as_mut_ptr()) };
            }
        } else {
            for b in 0..blocks {
                let (x, at) = (&self.data[b * BLOCK..][..BLOCK], b / 2 * 64 + b % 2 * 16);
                for i in 0..16 {
                    (self.paired[at + i], self.paired[at + 32 + i]) = (x[i], x[16 + i]);
                }
                self.sums[b] = x.iter().map(|&v| v as i32).sum();
            }
        }
        for b in 0..blocks {
            self.ordered[slot(b, blocks)] = self.scales[b];
        }
        for group in self.sums[..blocks].chunks_mut(8) {
            reorder(group);
        }
    }
}

/// Where block `b` of a row of `blocks` (a multiple of 4) keeps its factor,
/// offset and sums: the assembly adds up 8 blocks at once and gets them in the
/// order 0 2 4 6 1 3 5 7, or the last 4 in the order 0 2 1 3.
pub fn slot(b: usize, blocks: usize) -> usize {
    let start = b / 8 * 8;
    start + if start + 8 <= blocks { [0, 4, 1, 5, 2, 6, 3, 7][b % 8] } else { [0, 2, 1, 3][b % 8] }
}

/// Larger floats have larger keys. Integers, since the kernel has no hardware floating point.
fn key(v: f32) -> u32 {
    let b = v.to_bits();
    if b >> 31 == 1 { !b } else { b | 1 << 31 }
}

/// The key of the `count`-th largest value (of the smallest, if there are fewer): a
/// radix search, 11, 11, then 10 bits at a time. Does not allocate.
pub fn least_key(values: &[f32], count: usize) -> u32 {
    if count == 0 || values.is_empty() {
        return u32::MAX;
    }
    let (mut prefix, mut need) = (0u32, count.min(values.len()));
    for (shift, width) in [(21, 11), (10, 11), (0, 10)] {
        let mut bins = [0u32; 1 << 11];
        let top = shift + width;
        for &v in values {
            let k = key(v);
            if top == 32 || k >> top == prefix {
                bins[(k >> shift) as usize & ((1 << width) - 1)] += 1;
            }
        }
        let mut b = (1 << width) - 1;
        while (bins[b] as usize) < need {
            need -= bins[b] as usize;
            b -= 1;
        }
        prefix = prefix << width | b as u32;
    }
    prefix
}

/// Adds to `rows` every row whose value has at least this key: with one from
/// `least_key`, the `count` largest and any that tie with the last of them.
pub fn from_key(values: &[f32], least: u32, rows: &mut Vec<u32>) {
    rows.extend(values.iter().enumerate().filter(|(_, v)| key(**v) >= least).map(|(i, _)| i as u32));
}

/// Puts a group of 8 or 4 values, in block order, in `slot` order.
pub fn reorder<T: Copy + Default>(group: &mut [T]) {
    let mut old = [T::default(); 8];
    old[..group.len()].copy_from_slice(group);
    for (b, v) in old[..group.len()].iter().enumerate() {
        group[slot(b, group.len())] = *v;
    }
}

/// Weights in blocks of 32 with a factor each, and 4-bit values q kept in pairs
/// of blocks A, B: A's 16 bytes, then B's, byte i = q[i] | q[i + 16] << 4.
/// - 4 or 5 bits, as the model file has them: weight = factor * (q * times[0] -
///   times[1]), or factor * q - offset. About 5 to 6 bits a weight instead of 9.
/// - 8 bits split in two halves (`low` not empty): weight = factor * (16 h + l)
///   with h = q - 8 and l in `low`. The high halves alone give a first guess of
///   every score, at half the bytes; see `guess_many`.
#[derive(Default)]
pub struct Packed {
    pub nibbles: Vec<u8>,
    /// Fifth bits of q, or empty. Per pair of blocks: bits 0-15 of A then of B,
    /// then bits 16-31 of A then of B.
    pub high: Vec<u32>,
    /// Low halves of 8-bit weights, laid out like `nibbles`, or empty.
    pub low: Vec<u8>,
    /// With `low`: the top 2 bits of each weight, for a first guess from a quarter
    /// of the bytes, laid out as `LLM_UNPACK2` reads them. Empty until `add_quarters`.
    pub quarters: Vec<u8>,
    /// Per block, in `slot` order, if there are no offsets (Q4_K has them): the
    /// factor as a half float, as the file keeps it, 2 bytes instead of 4.
    pub halves: Vec<u16>,
    /// Q4_K, per block like `halves`, else empty: factor = d * level and
    /// offset = dmin * min, with levels and mins of 6 bits as the file keeps them.
    pub levels: Vec<u8>,
    pub mins: Vec<u8>,
    /// Q4_K: d and dmin per 8 blocks (256 weights), else empty.
    pub supers: Vec<f32>,
    pub times: [i32; 2],
}

/// Value `i` of block `b`, counting blocks over all rows, in nibbles laid out as in `Packed`.
fn nibble(nibbles: &[u8], b: usize, i: usize) -> i32 {
    let byte = nibbles[b / 2 * 32 + b % 2 * 16 + i % 16];
    (if i < 16 { byte & 15 } else { byte >> 4 }) as i32
}

/// Byte `g` of `Packed::quarters`, from the 4-bit high halves h + 8 in `nibbles`:
/// the top 2 bits of each, for value j of blocks A and B, then value 16 + j.
fn quarter(nibbles: &[u8], g: usize) -> u8 {
    let (a, b) = (nibbles[g / 16 * 32 + g % 16], nibbles[g / 16 * 32 + 16 + g % 16]);
    (a >> 2 & 3) | (b >> 2 & 3) << 2 | (a >> 6 & 3) << 4 | (b >> 6 & 3) << 6
}

impl Packed {
    /// q of value `i` of block `b`.
    fn value(&self, b: usize, i: usize) -> i32 {
        let high = match self.high.is_empty() {
            true => 0,
            false => (self.high[b / 2 * 2 + i / 16] >> (b % 2 * 16 + i % 16) & 1) as i32,
        };
        nibble(&self.nibbles, b, i) | high << 4
    }

    /// The factor of the block at `s`, in `slot` order.
    fn factor(&self, s: usize) -> f32 {
        match self.halves.is_empty() {
            true => self.supers[s / 8 * 2] * self.levels[s] as f32,
            false => crate::gguf::half(&self.halves[s].to_le_bytes()),
        }
    }

    /// The offset of the block at `s`, for Q4_K.
    fn offset(&self, s: usize) -> f32 {
        self.supers[s / 8 * 2 + 1] * self.mins[s] as f32
    }

    fn has_offsets(&self) -> bool {
        !self.mins.is_empty()
    }

    /// The weight divided by its factor, if there is no offset.
    fn level(&self, b: usize, i: usize) -> i32 {
        let low = if self.low.is_empty() { 0 } else { nibble(&self.low, b, i) };
        self.value(b, i) * self.times[0] - self.times[1] + low
    }

    /// Weight `i` of block `b`, where the block's factor and offset are at `s`.
    fn weight(&self, b: usize, i: usize, s: usize) -> f32 {
        match self.has_offsets() {
            false => self.level(b, i) as f32 * self.factor(s),
            true => self.value(b, i) as f32 * self.factor(s) - self.offset(s),
        }
    }

    /// Turns factors and offsets in block order, and fifth bits one word per block,
    /// into the order the assembly reads.
    pub fn arrange(&mut self, blocks: usize) {
        for list in [&mut self.levels, &mut self.mins] {
            for row in list.chunks_exact_mut(blocks) {
                row.chunks_mut(8).for_each(reorder);
            }
        }
        for row in self.halves.chunks_exact_mut(blocks) {
            row.chunks_mut(8).for_each(reorder);
        }
        for pair in self.high.chunks_exact_mut(2) {
            let (a, b) = (pair[0], pair[1]);
            pair[0] = a & 0xFFFF | b << 16;
            pair[1] = a >> 16 | b & 0xFFFF_0000;
        }
    }
}

/// Q6_K weights, kept exactly: weight = factor * scale * (q - 32), with q of 6
/// bits, a scale per 16 weights and a factor per 256 (8 blocks).
#[derive(Default)]
pub struct Six {
    /// The low 4 bits of q, laid out like `Packed::nibbles`.
    pub nibbles: Vec<u8>,
    /// The top 2 bits of q, 16 bytes per pair of blocks A, B: byte j holds those of
    /// value j of A, of B, then of value 16 + j of A, of B, from the lowest bits.
    pub high: Vec<u8>,
    /// Per 16 weights, in order.
    pub scales: Vec<i8>,
    /// Per 256 weights.
    pub factors: Vec<f32>,
}

impl Six {
    /// q - 32 and the scale of value `i` of block `b`, counting blocks over all rows.
    fn value(&self, b: usize, i: usize) -> (i32, i32) {
        let top = self.high[b / 2 * 16 + i % 16] >> (b % 2 * 2 + i / 16 * 4) & 3;
        let q = nibble(&self.nibbles, b, i) | (top as i32) << 4;
        (q - 32, self.scales[b * 2 + i / 16] as i32)
    }

    fn weight(&self, b: usize, i: usize) -> f32 {
        let (q, scale) = self.value(b, i);
        self.factors[b / 8] * (scale as f32 * q as f32)
    }
}

/// Results that cores write at different places.
struct Shared(*mut f32);
// SAFETY: users write disjoint parts only.
unsafe impl Sync for Shared {}
impl Shared {
    fn at(&self, i: usize) -> *mut f32 {
        self.0.wrapping_add(i)
    }
}

/// An 8-bit matrix. Rows are multiples of `BLOCK` long.
pub struct Matrix {
    pub rows: usize,
    pub cols: usize,
    /// Values stay within -127..=127, which the assembly relies on.
    pub data: Vec<i8>,
    pub scales: Vec<f32>,
    /// If set, the weights are here instead, and `data` and `scales` are empty.
    pub packed: Option<Packed>,
    /// The same for Q6_K weights.
    pub six: Option<Six>,
}

impl Matrix {
    /// out = self * x
    #[cfg(test)]
    pub fn apply(&self, x: &Quantized, out: &mut [f32]) {
        self.apply_with(x, out, avx2());
    }

    #[cfg(test)]
    fn apply_with(&self, x: &Quantized, out: &mut [f32], fast: bool) {
        match fast {
            true => self.apply_many(core::slice::from_ref(x), out),
            false => self.apply_plain(x, out),
        }
    }

    /// out = self * x for every x, the results one after another. Each piece of
    /// the matrix is read from memory once for all of them and stays in cache, so
    /// several tokens cost little more than one.
    pub fn apply_many(&self, xs: &[Quantized], out: &mut [f32]) {
        if let Some(p) = &self.packed {
            return self.apply_packed(p, xs, out);
        }
        if let Some(six) = &self.six {
            return self.apply_six(six, xs, out);
        }
        let blocks = self.cols / BLOCK;
        assert!(out.len() == self.rows * xs.len() && xs.iter().all(|x| x.scales.len() >= blocks));
        assert!(self.data.len() == self.rows * self.cols && self.scales.len() == self.rows * blocks);
        if !avx2() {
            return xs.iter().zip(out.chunks_exact_mut(self.rows)).for_each(|(x, out)| self.apply_plain(x, out));
        }
        let out = Shared(out.as_mut_ptr());
        // Only the row numbers are split among the cores.
        let mut rows = vec![(); self.rows];
        for_pieces(&mut rows, SHARE.div_ceil(self.cols), |row, piece| {
            for (j, x) in xs.iter().enumerate() {
                let args = MatVec {
                    weights: self.data[row * self.cols..].as_ptr(),
                    weight_scales: self.scales[row * blocks..].as_ptr(),
                    x: x.data.as_ptr(),
                    x_scales: x.scales.as_ptr(),
                    out: out.at(j * self.rows + row),
                    blocks,
                    rows: piece.len(),
                };
                // SAFETY: all sizes were checked above, and pieces never share rows.
                unsafe { rustos_llm_matvec(&args) };
            }
        });
    }

    fn apply_packed(&self, p: &Packed, xs: &[Quantized], out: &mut [f32]) {
        if !avx2() {
            return xs.iter().zip(out.chunks_exact_mut(self.rows)).for_each(|(x, out)| self.packed_plain(p, x, out));
        }
        self.pass(p, &p.nibbles, p.times, false, xs, 0..self.rows, out);
        if !p.low.is_empty() {
            self.pass(p, &p.low, [1, 0], true, xs, 0..self.rows, out);
        }
    }

    /// For 8-bit weights split in halves: twice a first guess at out = self * x for
    /// every x, from the top 2 bits of each weight if `add_quarters` kept them, else
    /// from the high halves. Each guess is off by at most 31.5 (7.5 from the high
    /// halves) times the block's factor times the sum of |x| over the block, and
    /// usually far less.
    pub fn guess_many(&self, xs: &[Quantized], out: &mut [f32]) {
        let p = self.packed.as_ref().filter(|p| !p.low.is_empty()).expect("weights split in halves");
        if !avx2() {
            return self.apply_packed(p, xs, out); // exact is a fine guess
        }
        if !p.quarters.is_empty() {
            // The top 2 bits t of v + 128: factor * (64 t - 128 + 31.5) * 2
            return self.pass(p, &p.quarters, [128, 193], false, xs, 0..self.rows, out);
        }
        // factor * (16 h + 7.5) * 2 = factor * (32 q - 241), with h = q - 8
        self.pass(p, &p.nibbles, [32, 241], false, xs, 0..self.rows, out);
    }

    /// For 8-bit weights split in halves: keeps the top 2 bits of each weight as
    /// well, so `guess_many` reads a quarter of the bytes. Costs an eighth more memory.
    pub fn add_quarters(&mut self) {
        let Some(p) = self.packed.as_mut().filter(|p| !p.low.is_empty()) else { return };
        let mut quarters = vec![0u8; p.nibbles.len() / 2];
        let nibbles = &p.nibbles;
        for_pieces(&mut quarters, SHARE, |first, piece| {
            for (i, q) in piece.iter_mut().enumerate() {
                *q = quarter(nibbles, first + i);
            }
        });
        p.quarters = quarters;
    }

    /// out[r] = row r * x for the rows listed, each at most once; others untouched.
    pub fn apply_rows(&self, x: &Quantized, rows: &[u32], out: &mut [f32]) {
        let p = self.packed.as_ref().filter(|p| !p.low.is_empty()).expect("weights split in halves");
        if !avx2() {
            let mut all = vec![0.0; self.rows];
            self.packed_plain(p, x, &mut all);
            return rows.iter().for_each(|&r| out[r as usize] = all[r as usize]);
        }
        assert!(x.len == self.cols && out.len() == self.rows);
        assert!(rows.iter().all(|&r| (r as usize) < self.rows));
        // A couple of thousand rows, so on every core: each piece reads about `SHARE` bytes.
        let (shared, mut list) = (Shared(out.as_mut_ptr()), vec![(); rows.len()]);
        for_pieces(&mut list, SHARE.div_ceil(self.cols), |first, piece| {
            for &r in &rows[first..first + piece.len()] {
                for (nibbles, times, add) in [(&p.nibbles, p.times, false), (&p.low, [1, 0], true)] {
                    let vectors = self.vectors(core::slice::from_ref(x), |_| shared.at(r as usize));
                    let args = self.args(p, nibbles, times, add, &vectors[..1], r as usize, 1);
                    // SAFETY: `args` checked the sizes, and `out[r]` is the one value
                    // written; rows are listed once each, so pieces never share one.
                    unsafe { rustos_llm_matvec4(&args) };
                }
            }
        });
    }

    /// Up to `VECTORS` vectors for the assembly, results for the j-th from `out(j)` on.
    fn vectors(&self, xs: &[Quantized], out: impl Fn(usize) -> *mut f32) -> [Vector<i32>; VECTORS] {
        assert!((1..=VECTORS).contains(&xs.len()) && xs.iter().all(|x| x.len == self.cols));
        core::array::from_fn(|j| {
            let x = &xs[j.min(xs.len() - 1)];
            Vector { x: x.paired.as_ptr(), scales: x.ordered.as_ptr(), sums: x.sums.as_ptr(), out: out(j) }
        })
    }

    /// The assembly's arguments for `rows` rows from `row` on.
    #[allow(clippy::too_many_arguments)]
    fn args(&self, p: &Packed, nibbles: &[u8], times: [i32; 2], add: bool, vectors: &[Vector<i32>], row: usize, rows: usize) -> MatVec4 {
        let (blocks, cols) = (self.cols / BLOCK, self.cols);
        assert!(blocks % 4 == 0 && rows > 0 && row + rows <= self.rows);
        // 4-bit values, or 2-bit ones for `quarters`.
        let per_row = nibbles.len() / self.rows;
        assert!(per_row * self.rows == nibbles.len() && (per_row == cols / 2 || per_row == cols / 4));
        let factors = self.rows * blocks;
        assert!(match p.has_offsets() {
            false => p.halves.len() == factors && p.levels.is_empty() && p.supers.is_empty(),
            // Groups of 8 blocks share d and dmin; the assembly has no path for 4.
            true => p.levels.len() == factors && p.mins.len() == factors && p.supers.len() == factors / 4 && blocks % 8 == 0 && p.halves.is_empty(),
        });
        assert!(p.high.is_empty() || p.high.len() == self.rows * blocks);
        let at = row * blocks;
        MatVec4 {
            nibbles: nibbles[row * per_row..].as_ptr(),
            // Fifth bits belong to `nibbles` only.
            high: if p.high.is_empty() || nibbles.as_ptr() != p.nibbles.as_ptr() {
                core::ptr::null()
            } else {
                p.high[at..].as_ptr()
            },
            factors: match p.has_offsets() {
                false => p.halves[at..].as_ptr().cast(),
                true => p.levels[at..].as_ptr(),
            },
            offsets: if p.has_offsets() { p.mins[at..].as_ptr() } else { core::ptr::null() },
            vectors: vectors.as_ptr(),
            count: vectors.len(),
            blocks,
            rows,
            times,
            add: add as u64,
            supers: if p.has_offsets() { p.supers[at / 8 * 2..].as_ptr() } else { core::ptr::null() },
        }
    }

    /// One pass of the assembly over `nibbles` for rows `range` (on all cores if
    /// there are many), results for x number j at j * range.len() in `out`.
    #[allow(clippy::too_many_arguments)]
    fn pass(&self, p: &Packed, nibbles: &[u8], times: [i32; 2], add: bool, xs: &[Quantized], range: core::ops::Range<usize>, out: &mut [f32]) {
        let count = range.len();
        assert!(range.end <= self.rows && out.len() == count * xs.len());
        let out = Shared(out.as_mut_ptr());
        let mut list = vec![(); count];
        let two_bit = nibbles.len() == self.rows * self.cols / 4;
        let row_bytes = nibbles.len() / self.rows;
        for_pieces(&mut list, SHARE.div_ceil(row_bytes), |first, piece| {
            for (c, xs) in xs.chunks(VECTORS).enumerate() {
                let vectors = self.vectors(xs, |j| out.at((c * VECTORS + j) * count + first));
                let args = self.args(p, nibbles, times, add, &vectors[..xs.len()], range.start + first, piece.len());
                // SAFETY: `args` checked the sizes, and pieces never share rows.
                unsafe {
                    match two_bit {
                        true => rustos_llm_matvec2(&args),
                        false => rustos_llm_matvec4(&args),
                    }
                }
            }
        });
    }

    /// The same sums as the assembly, block by block.
    fn packed_plain(&self, p: &Packed, x: &Quantized, out: &mut [f32]) {
        let blocks = self.cols / BLOCK;
        for (r, o) in out.iter_mut().enumerate() {
            *o = 0.0;
            for b in 0..blocks {
                let (s, at, f) = (slot(b, blocks), r * blocks + b, r * blocks + slot(b, blocks));
                let x8 = &x.data[b * BLOCK..][..BLOCK];
                let part = match p.has_offsets() {
                    false => x8.iter().enumerate().map(|(i, &v)| p.level(at, i) * v as i32).sum::<i32>() as f32 * p.factor(f),
                    true => {
                        let sum: i32 = x8.iter().enumerate().map(|(i, &v)| p.value(at, i) * v as i32).sum();
                        sum as f32 * p.factor(f) - x.sums[s] as f32 * p.offset(f)
                    }
                };
                *o += part * x.ordered[s];
            }
        }
    }

    fn apply_six(&self, six: &Six, xs: &[Quantized], out: &mut [f32]) {
        let (blocks, cols) = (self.cols / BLOCK, self.cols);
        assert!(blocks > 0 && blocks % 8 == 0 && out.len() == self.rows * xs.len() && xs.iter().all(|x| x.len == cols));
        let n = self.rows * cols;
        assert!(six.nibbles.len() == n / 2 && six.high.len() == n / 4 && six.scales.len() == n / 16 && six.factors.len() == n / 256);
        if !avx2() {
            return xs.iter().zip(out.chunks_exact_mut(self.rows)).for_each(|(x, out)| self.six_plain(six, x, out));
        }
        let out = Shared(out.as_mut_ptr());
        let mut list = vec![(); self.rows];
        // About 0.83 bytes per weight.
        for_pieces(&mut list, SHARE.div_ceil(cols * 5 / 6), |first, piece| {
            let at = first * cols;
            for (c, xs) in xs.chunks(VECTORS).enumerate() {
                let vectors: [Vector<i16>; VECTORS] = core::array::from_fn(|j| {
                    let x = &xs[j.min(xs.len() - 1)];
                    let out = out.at((c * VECTORS + j) * self.rows + first);
                    Vector { x: x.interleaved.as_ptr(), scales: x.ordered.as_ptr(), sums: x.halves.as_ptr(), out }
                });
                let args = MatVec6 {
                    nibbles: six.nibbles[at / 2..].as_ptr(),
                    high: six.high[at / 4..].as_ptr(),
                    scales: six.scales[at / 16..].as_ptr(),
                    factors: six.factors[at / 256..].as_ptr(),
                    vectors: vectors.as_ptr(),
                    count: xs.len(),
                    blocks,
                    rows: piece.len(),
                };
                // SAFETY: all sizes were checked above, and pieces never share rows.
                unsafe { rustos_llm_matvec6(&args) };
            }
        });
    }

    /// The same sums as the assembly, block by block.
    fn six_plain(&self, six: &Six, x: &Quantized, out: &mut [f32]) {
        let blocks = self.cols / BLOCK;
        for (r, o) in out.iter_mut().enumerate() {
            *o = 0.0;
            for b in 0..blocks {
                let x8 = &x.data[b * BLOCK..][..BLOCK];
                let sum: i32 = (0..BLOCK).map(|i| six.value(r * blocks + b, i)).zip(x8).map(|((q, s), &v)| q * s * v as i32).sum();
                *o += sum as f32 * six.factors[(r * blocks + b) / 8] * x.scales[b];
            }
        }
    }

    fn apply_plain(&self, x: &Quantized, out: &mut [f32]) {
        let blocks = self.cols / BLOCK;
        for (r, o) in out.iter_mut().enumerate() {
            *o = 0.0;
            for b in 0..blocks {
                let w = &self.data[r * self.cols + b * BLOCK..][..BLOCK];
                let sum: i32 = w.iter().zip(&x.data[b * BLOCK..]).map(|(&w, &x)| w as i32 * x as i32).sum();
                *o += sum as f32 * (self.scales[r * blocks + b] * x.scales[b]);
            }
        }
    }

    pub fn row(&self, r: usize, out: &mut [f32]) {
        if let Some(six) = &self.six {
            let blocks = self.cols / BLOCK;
            for (i, o) in out.iter_mut().enumerate() {
                *o = six.weight(r * blocks + i / BLOCK, i % BLOCK);
            }
            return;
        }
        if let Some(p) = &self.packed {
            let blocks = self.cols / BLOCK;
            for (i, o) in out.iter_mut().enumerate() {
                *o = p.weight(r * blocks + i / BLOCK, i % BLOCK, r * blocks + slot(i / BLOCK, blocks));
            }
            return;
        }
        let scales = &self.scales[r * (self.cols / BLOCK)..];
        for (i, (o, &w)) in out.iter_mut().zip(&self.data[r * self.cols..][..self.cols]).enumerate() {
            *o = w as f32 * scales[i / BLOCK];
        }
    }
}

pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len());
    let whole = if avx2() { a.len() / 8 * 8 } else { 0 };
    let mut sum = 0.0;
    if whole > 0 {
        // SAFETY: `whole` lies within both slices.
        unsafe { rustos_llm_dot(a.as_ptr(), b.as_ptr(), whole, &mut sum) };
    }
    sum + a[whole..].iter().zip(&b[whole..]).map(|(a, b)| a * b).sum::<f32>()
}

/// dst = dst * src * factor
pub fn mul(dst: &mut [f32], src: &[f32], factor: f32) {
    assert_eq!(dst.len(), src.len());
    let whole = if avx2() { dst.len() / 8 * 8 } else { 0 };
    // SAFETY: `whole` lies within both slices.
    unsafe { rustos_llm_mul_if(whole, dst, src, &factor) };
    for (d, s) in dst[whole..].iter_mut().zip(&src[whole..]) {
        *d = *d * factor * s;
    }
}

unsafe fn rustos_llm_mul_if(n: usize, dst: &mut [f32], src: &[f32], factor: &f32) {
    if n > 0 {
        rustos_llm_mul(dst.as_mut_ptr(), src.as_ptr(), n, factor);
    }
}

/// Kept for checking the assembly's exp against the math library.
#[cfg(test)]
pub fn exp(x: &mut [f32]) {
    let whole = if avx2() { x.len() / 8 * 8 } else { 0 };
    if whole > 0 {
        // SAFETY: `whole` lies within the slice.
        unsafe { rustos_llm_exp(x.as_mut_ptr(), whole) };
    }
    for v in &mut x[whole..] {
        *v = libm::expf(*v);
    }
}

/// out[i] = dot(a, row i), for rows of `a.len()` values. One call for all rows,
/// with the same result as `dot` on each.
pub fn dots(a: &[f32], rows: &[f32], out: &mut [f32]) {
    let n = a.len();
    assert!(n > 0 && rows.len() >= out.len() * n);
    if avx2() && n % 8 == 0 {
        let args = Rows { a: a.as_ptr(), rows: rows.as_ptr(), n, count: out.len(), out: out.as_mut_ptr() };
        // SAFETY: sizes checked above.
        unsafe { rustos_llm_dots(&args) };
        return;
    }
    for (o, row) in out.iter_mut().zip(rows.chunks_exact(n)) {
        *o = dot(a, row);
    }
}

/// out += weights[i] * row i, for rows of `out.len()` values, in order: the same
/// result as `axpy` row by row.
pub fn mix(weights: &[f32], rows: &[f32], out: &mut [f32]) {
    let n = out.len();
    assert!(n > 0 && rows.len() >= weights.len() * n);
    if avx2() && n % 8 == 0 {
        let args = Rows { a: weights.as_ptr(), rows: rows.as_ptr(), n, count: weights.len(), out: out.as_mut_ptr() };
        // SAFETY: sizes checked above.
        unsafe { rustos_llm_mix(&args) };
        return;
    }
    for (&w, row) in weights.iter().zip(rows.chunks_exact(n)) {
        ai::simd::axpy(out, w, row);
    }
}

/// The largest value.
pub fn max(x: &[f32]) -> f32 {
    let whole = if avx2() { x.len() / 8 * 8 } else { 0 };
    let mut m = f32::NEG_INFINITY;
    if whole > 0 {
        // SAFETY: `whole` lies within the slice and is at least 8.
        unsafe { rustos_llm_max(x.as_ptr(), whole, &mut m) };
    }
    x[whole..].iter().copied().fold(m, f32::max)
}

/// Turn scores into shares that add up to 1: exp((x - max) * factor), scaled.
pub fn softmax(x: &mut [f32], factor: f32) {
    let whole = if avx2() { x.len() / 8 * 8 } else { 0 };
    let max = max(x);
    let mut total = 0.0;
    if whole > 0 {
        // SAFETY: as above.
        unsafe { rustos_llm_shifted_exp(x.as_mut_ptr(), whole, [max, factor].as_ptr(), &mut total) };
    }
    for v in &mut x[whole..] {
        *v = libm::expf((*v - max) * factor);
        total += *v;
    }
    let scale = 1.0 / total;
    if whole > 0 {
        // SAFETY: as above.
        unsafe { rustos_llm_scale(x.as_mut_ptr(), whole, &scale) };
    }
    for v in &mut x[whole..] {
        *v *= scale;
    }
}

pub fn silu(x: &mut [f32]) {
    let whole = if avx2() { x.len() / 8 * 8 } else { 0 };
    if whole > 0 {
        // SAFETY: `whole` lies within the slice.
        unsafe { rustos_llm_silu(x.as_mut_ptr(), whole) };
    }
    for v in &mut x[whole..] {
        *v /= 1.0 + libm::expf(-*v);
    }
}

/// Rotate the pairs (x[i], x[i + n/2]). `cos_sin` holds n/2 cosines, then n/2 sines.
pub fn rotate(x: &mut [f32], cos_sin: &[f32]) {
    assert!(x.len() == cos_sin.len() && x.len() % 2 == 0);
    let half = x.len() / 2;
    let (a, b) = x.split_at_mut(half);
    if avx2() && half % 8 == 0 {
        // SAFETY: a, b and both halves of `cos_sin` are `half` long.
        unsafe { rustos_llm_rotate(a.as_mut_ptr(), b.as_mut_ptr(), cos_sin.as_ptr(), half) };
        return;
    }
    for i in 0..half {
        let (c, s) = (cos_sin[i], cos_sin[half + i]);
        (a[i], b[i]) = (a[i] * c - b[i] * s, b[i] * c + a[i] * s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ai::tensor::Rng;

    fn random(n: usize, scale: f32, seed: u64) -> Vec<f32> {
        let mut rng = Rng(seed);
        (0..n).map(|_| rng.uniform() * scale).collect()
    }
    fn close(a: &[f32], b: &[f32], tolerance: f32) {
        for (i, (a, b)) in a.iter().zip(b).enumerate() {
            assert!((a - b).abs() <= tolerance * (1.0 + a.abs()), "at {i}: {a} and {b}");
        }
    }

    #[test]
    fn assembly_matches_plain_code() {
        assert!(ai::simd::detect(), "these tests need AVX2");
        let mut src = random(BLOCK * 5, 3.0, 1);
        src[BLOCK..2 * BLOCK].fill(0.0);
        let (mut fast, mut slow) = (Quantized::new(src.len()), Quantized::new(src.len()));
        fast.set_with(&src, true);
        slow.set_with(&src, false);
        assert_eq!(fast.data, slow.data);
        close(&fast.scales, &slow.scales, 1e-6);

        for blocks in [1, 3, 4, 5, 8, 11] {
            let (rows, cols) = (7, blocks * BLOCK);
            let mut x = Quantized::new(cols);
            x.set(&random(cols, 3.0, 4));
            let data: Vec<i8> = random(rows * cols, 127.0, 2).iter().map(|v| *v as i8).collect();
            let m = Matrix { rows, cols, data, scales: random(rows * blocks, 0.1, 3), packed: None, six: None };
            let (mut a, mut b) = (vec![0.0; rows], vec![0.0; rows]);
            m.apply_with(&x, &mut a, true);
            m.apply_with(&x, &mut b, false);
            close(&a, &b, 1e-4);
        }
    }

    #[test]
    fn attention_rows_match_one_call_per_row() {
        ai::simd::detect();
        for (n, count) in [(64, 1), (64, 37), (8, 5), (12, 3)] {
            let (a, rows, w) = (random(n, 1.0, 1), random(n * count, 1.0, 2), random(count, 1.0, 3));
            let mut out = vec![0.0; count];
            dots(&a, &rows, &mut out);
            let each: Vec<f32> = rows.chunks_exact(n).map(|r| dot(&a, r)).collect();
            assert_eq!(out, each);
            let (mut fast, mut slow) = (random(n, 1.0, 4), random(n, 1.0, 4));
            mix(&w, &rows, &mut fast);
            for (&w, r) in w.iter().zip(rows.chunks_exact(n)) {
                ai::simd::axpy(&mut slow, w, r);
            }
            assert_eq!(fast, slow);
        }
    }

    #[test]
    fn softmax_matches_plain_code() {
        ai::simd::detect();
        for n in [1, 7, 8, 9, 33, 200] {
            let x = random(n, 20.0, n as u64);
            let mut fast = x.clone();
            softmax(&mut fast, 0.125);
            let max = x.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            let e: Vec<f32> = x.iter().map(|v| libm::expf((v - max) * 0.125)).collect();
            let total: f32 = e.iter().sum();
            close(&fast, &e.iter().map(|v| v / total).collect::<Vec<_>>(), 1e-5);
            assert!((fast.iter().sum::<f32>() - 1.0).abs() < 1e-5);
        }
    }

    #[test]
    fn six_bit_weights_match_plain_code() {
        assert!(ai::simd::detect(), "this test needs AVX2");
        let mut rng = Rng(23);
        let mut bytes = |n: usize| -> Vec<u8> { (0..n).map(|_| (rng.uniform().to_bits() >> 7) as u8).collect() };
        for blocks in [8, 16, 152] {
            let (rows, cols) = (9, blocks * BLOCK);
            let n = rows * cols;
            let six = Six {
                nibbles: bytes(n / 2),
                high: bytes(n / 4),
                scales: bytes(n / 16).into_iter().map(|b| b as i8).collect(),
                factors: random(n / 256, 0.01, 60 + blocks as u64),
            };
            let m = Matrix { rows, cols, data: Vec::new(), scales: Vec::new(), packed: None, six: Some(six) };
            let mut x = Quantized::new(cols);
            x.set(&random(cols, 3.0, 70));
            let (mut fast, mut slow) = (vec![0.0; rows], vec![0.0; rows]);
            m.apply_many(core::slice::from_ref(&x), &mut fast);
            m.six_plain(m.six.as_ref().unwrap(), &x, &mut slow);
            close(&fast, &slow, 1e-4);
            // Several at once give the same bits as one at a time.
            let xs: Vec<Quantized> = (0..11)
                .map(|i| {
                    let mut x = Quantized::new(cols);
                    x.set(&random(cols, 3.0, 80 + i));
                    x
                })
                .collect();
            let (mut all, mut one) = (vec![0.0; rows * xs.len()], vec![0.0; rows]);
            m.apply_many(&xs, &mut all);
            for (x, got) in xs.iter().zip(all.chunks_exact(rows)) {
                m.apply_many(core::slice::from_ref(x), &mut one);
                assert_eq!(one, got);
            }
            // Against the weights one by one.
            let mut w = vec![0.0; cols];
            for (r, got) in fast.iter().enumerate() {
                m.row(r, &mut w);
                let want: f64 = (0..cols).map(|i| w[i] as f64 * x.data[i] as f64 * x.scales[i / BLOCK] as f64).sum();
                assert!((*got as f64 - want).abs() <= 1e-3 * (1.0 + want.abs()), "{blocks} blocks, row {r}: {got} {want}");
            }
        }
    }

    #[test]
    fn packed_weights_match_plain_code() {
        assert!(ai::simd::detect(), "this test needs AVX2");
        let mut rng = Rng(21);
        for (high, offsets, low, times) in [(false, false, false, [1, 8]), (true, false, false, [1, 16]), (false, true, false, [1, 0]), (false, false, true, [16, 128])] {
            // Q4_K comes in groups of 8 blocks.
            for blocks in [4, 8, 12, 28, 152].into_iter().filter(|b| !offsets || b % 8 == 0) {
                let (rows, cols) = (9, blocks * BLOCK);
                let n = rows * cols;
                let mut p = Packed {
                    nibbles: (0..n / 2).map(|_| (rng.uniform().to_bits() >> 3) as u8).collect(),
                    high: if high { (0..n / BLOCK).map(|_| rng.uniform().to_bits().wrapping_mul(2654435761)).collect() } else { Vec::new() },
                    // Half floats from 2^-14 to below 2^-3, either sign.
                    halves: if offsets { Vec::new() } else { (0..n / BLOCK).map(|_| 0x0400 + (rng.uniform().to_bits() >> 9) as u16 % 0x2C00 | (rng.uniform().to_bits() & 0x8000) as u16).collect() },
                    // Levels and mins of 6 bits, d and dmin per 8 blocks.
                    levels: if offsets { (0..n / BLOCK).map(|_| (rng.uniform().to_bits() >> 9) as u8 & 63).collect() } else { Vec::new() },
                    mins: if offsets { (0..n / BLOCK).map(|_| (rng.uniform().to_bits() >> 9) as u8 & 63).collect() } else { Vec::new() },
                    supers: if offsets { random(n / BLOCK / 4, 0.01, 40).iter().map(|v| v.abs()).collect() } else { Vec::new() },
                    low: if low { (0..n / 2).map(|_| (rng.uniform().to_bits() >> 5) as u8).collect() } else { Vec::new() },
                    quarters: Vec::new(),
                    times,
                };
                p.arrange(blocks);
                let mut m = Matrix { rows, cols, data: Vec::new(), scales: Vec::new(), packed: Some(p), six: None };
                let (mut fast, mut slow) = (Quantized::new(cols), Quantized::new(cols));
                let src = random(cols, 3.0, 50);
                fast.set_with(&src, true);
                slow.set_with(&src, false);
                assert_eq!((&fast.paired, &fast.sums), (&slow.paired, &slow.sums));
                let (mut a, mut b) = (vec![0.0; rows], vec![0.0; rows]);
                m.apply_many(core::slice::from_ref(&fast), &mut a);
                m.packed_plain(m.packed.as_ref().unwrap(), &fast, &mut b);
                close(&a, &b, 1e-4);
                // Several at once give the same bits as one at a time.
                let xs: Vec<Quantized> = (0..11)
                    .map(|i| {
                        let mut x = Quantized::new(cols);
                        x.set(&random(cols, 3.0, 80 + i));
                        x
                    })
                    .collect();
                let (mut all, mut one) = (vec![0.0; rows * xs.len()], vec![0.0; rows]);
                m.apply_many(&xs, &mut all);
                for (x, got) in xs.iter().zip(all.chunks_exact(rows)) {
                    m.apply_many(core::slice::from_ref(x), &mut one);
                    assert_eq!(one, got);
                }
                // Guesses from the high halves, then from the top 2 bits, stay within
                // their bound (half the range the dropped bits cover), and chosen rows are exact.
                for (quarters, error) in [(false, 7.5), (true, 31.5)].into_iter().filter(|_| low) {
                    if quarters {
                        m.add_quarters();
                    }
                    let mut guess = vec![0.0; rows];
                    m.guess_many(core::slice::from_ref(&fast), &mut guess);
                    let p = m.packed.as_ref().unwrap();
                    if quarters {
                        // Exactly the sum the assembly is meant to make.
                        let plain: Vec<f32> = (0..rows)
                            .map(|r| {
                                (0..blocks)
                                    .map(|b| {
                                        let x8 = &fast.data[b * BLOCK..][..BLOCK];
                                        let t: i32 = (0..BLOCK).map(|i| (p.level(r * blocks + b, i) + 128 >> 6) * x8[i] as i32).sum();
                                        let sum: i32 = x8.iter().map(|&v| v as i32).sum();
                                        (128 * t - 193 * sum) as f32 * p.factor(r * blocks + slot(b, blocks)) * fast.scales[b]
                                    })
                                    .sum()
                            })
                            .collect();
                        close(&guess, &plain, 1e-4);
                    }
                    for r in 0..rows {
                        let bound: f32 = (0..blocks)
                            .map(|b| {
                                let l1: i32 = fast.data[b * BLOCK..][..BLOCK].iter().map(|v| (*v as i32).abs()).sum();
                                error * p.factor(r * blocks + slot(b, blocks)).abs() * fast.scales[b] * l1 as f32
                            })
                            .sum();
                        assert!((guess[r] / 2.0 - a[r]).abs() <= bound * 1.001 + 1e-4, "row {r}: {} {} {bound}", guess[r] / 2.0, a[r]);
                    }
                    let mut some = vec![f32::NEG_INFINITY; rows];
                    m.apply_rows(&fast, &[5, 0, 2], &mut some);
                    for r in 0..rows {
                        assert_eq!(some[r], if [5, 0, 2].contains(&r) { a[r] } else { f32::NEG_INFINITY });
                    }
                }
                // Against the weights one by one, which do not depend on the order of blocks.
                let mut w = vec![0.0; cols];
                for (r, got) in a.iter().enumerate() {
                    m.row(r, &mut w);
                    let want: f64 = (0..cols).map(|i| w[i] as f64 * fast.data[i] as f64 * fast.scales[i / BLOCK] as f64).sum();
                    assert!((*got as f64 - want).abs() <= 1e-3 * (1.0 + want.abs()), "{blocks} blocks, row {r}: {got} {want}");
                }
            }
        }
    }

    #[test]
    fn largest_finds_the_top_values() {
        let mut rng = Rng(9);
        for (len, count) in [(151_936, 256), (1000, 20), (50, 50), (50, 80), (7, 1)] {
            // Coarse values, so ties happen, and negative ones too.
            let values: Vec<f32> = (0..len).map(|_| (rng.uniform() * 40.0).round() / 4.0).collect();
            let mut rows = Vec::new();
            from_key(&values, least_key(&values, count), &mut rows);
            let mut sorted = values.clone();
            sorted.sort_by(|a, b| b.total_cmp(a));
            let least = sorted[count.min(len) - 1];
            let want: Vec<u32> = (0..len as u32).filter(|&i| values[i as usize] >= least).collect();
            assert_eq!(rows, want, "{len} values, top {count}");
        }
    }

    #[test]
    fn many_vectors_match_one_at_a_time() {
        ai::simd::detect();
        let (rows, cols) = (200, 3 * BLOCK);
        let data: Vec<i8> = random(rows * cols, 127.0, 5).iter().map(|v| *v as i8).collect();
        let m = Matrix { rows, cols, data, scales: random(rows * 3, 0.1, 6), packed: None, six: None };
        let xs: Vec<Quantized> = (0..5)
            .map(|i| {
                let mut x = Quantized::new(cols);
                x.set(&random(cols, 3.0, 10 + i));
                x
            })
            .collect();
        let mut all = vec![0.0; rows * xs.len()];
        m.apply_many(&xs, &mut all);
        for (x, got) in xs.iter().zip(all.chunks_exact(rows)) {
            let mut one = vec![0.0; rows];
            m.apply(x, &mut one);
            assert_eq!(one, got);
        }
    }

    #[test]
    fn extreme_values_do_not_overflow() {
        ai::simd::detect();
        for (w, x) in [(127i8, 1.0f32), (-127, 1.0), (127, -1.0), (-127, -1.0)] {
            let n = 5 * BLOCK;
            let m = Matrix { rows: 1, cols: n, data: vec![w; n], scales: vec![1.0; 5], packed: None, six: None };
            let mut q = Quantized::new(n);
            q.set(&vec![x; n]);
            let mut out = [0.0];
            m.apply(&q, &mut out);
            assert!((out[0] - w as f32 * x * n as f32).abs() < 0.05, "{}", out[0]);
        }
        // Q6_K: q = 63 or 0, scales 127 or -128.
        for (byte, q, scale, x) in [(255u8, 31.0, 127i8, 1.0f32), (255, 31.0, -128, -1.0), (0, -32.0, -128, 1.0), (0, -32.0, 127, -1.0)] {
            let n = 8 * BLOCK;
            let six = Six { nibbles: vec![byte; n / 2], high: vec![byte; n / 4], scales: vec![scale; n / 16], factors: vec![1.0] };
            let m = Matrix { rows: 1, cols: n, data: Vec::new(), scales: Vec::new(), packed: None, six: Some(six) };
            let mut v = Quantized::new(n);
            v.set(&vec![x; n]);
            let (mut out, want) = ([0.0], q * scale as f32 * x * n as f32);
            m.apply_many(core::slice::from_ref(&v), &mut out);
            assert!((out[0] / want - 1.0).abs() < 1e-5, "{} {want}", out[0]);
        }
    }

    #[test]
    fn functions_match_the_math_library() {
        ai::simd::detect();
        for n in [0, 5, 8, 37] {
            let x = random(n, 20.0, n as u64 + 1);
            let mut e = x.clone();
            exp(&mut e);
            for (x, e) in x.iter().zip(&e) {
                assert!((e / x.exp() - 1.0).abs() < 1e-6, "exp({x}) = {e}");
            }
            let mut s = x.clone();
            silu(&mut s);
            close(&s, &x.iter().map(|x| x / (1.0 + (-x).exp())).collect::<Vec<_>>(), 1e-6);
            let y = random(n, 2.0, 99);
            assert!((dot(&x, &y) - x.iter().zip(&y).map(|(a, b)| a * b).sum::<f32>()).abs() < 1e-3);
            let mut m = x.clone();
            mul(&mut m, &y, 0.5);
            close(&m, &x.iter().zip(&y).map(|(a, b)| a * b * 0.5).collect::<Vec<_>>(), 1e-6);
        }
        // Far outside the useful range the result must stay finite.
        let mut far = vec![-1e9, 1e9, -200.0, 200.0, -88.0, 88.0, 0.0, -0.0];
        exp(&mut far);
        assert!(far.iter().all(|v| v.is_finite()) && far[0] < 1e-30 && far[6] == 1.0);
    }

    #[test]
    fn rotation_keeps_lengths() {
        ai::simd::detect();
        for n in [6, 64] {
            let x = random(n, 1.0, 5);
            let angles = random(n / 2, 3.0, 6);
            let cs: Vec<f32> = angles.iter().map(|a| a.cos()).chain(angles.iter().map(|a| a.sin())).collect();
            let mut y = x.clone();
            rotate(&mut y, &cs);
            for i in 0..n / 2 {
                let (a, b, t) = (x[i], x[i + n / 2], angles[i]);
                assert!((y[i] - (a * t.cos() - b * t.sin())).abs() < 1e-5);
                assert!((y[i + n / 2] - (b * t.cos() + a * t.sin())).abs() < 1e-5);
            }
        }
    }
}
