//! The C runtime for Windows programs that take it from DLLs: what MSVC's
//! `/MD` programs import from ucrtbase (the api-ms-win-crt-* names) and
//! vcruntime140, and MinGW's from msvcrt. The kernel lays this image out
//! beside every Windows program and points those imports at its exports,
//! which `build.rs` lists. It runs in the program's user mode, on kernel32.
//!
//! Programs have one thread, so the runtime's state is plain statics.
#![no_std]
#![no_main]
#![allow(clippy::missing_safety_doc)]

use core::ffi::{c_char, c_int, c_void};
use core::ptr::{addr_of_mut, null, null_mut};

type Handle = isize;

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetStdHandle(n: u32) -> Handle;
    fn WriteFile(h: Handle, buf: *const u8, len: u32, written: *mut u32, overlapped: *mut c_void) -> i32;
    fn ReadFile(h: Handle, buf: *mut u8, len: u32, read: *mut u32, overlapped: *mut c_void) -> i32;
    fn CreateFileA(name: *const c_char, access: u32, share: u32, security: *mut c_void, disposition: u32, flags: u32, template: Handle) -> Handle;
    fn CloseHandle(h: Handle) -> i32;
    fn SetFilePointer(h: Handle, distance: i32, high: *mut i32, method: u32) -> u32;
    fn ExitProcess(code: u32) -> !;
    fn GetProcessHeap() -> Handle;
    fn HeapAlloc(heap: Handle, flags: u32, size: usize) -> *mut u8;
    fn HeapReAlloc(heap: Handle, flags: u32, p: *mut u8, size: usize) -> *mut u8;
    fn HeapFree(heap: Handle, flags: u32, p: *mut u8) -> i32;
    fn GetCommandLineA() -> *const c_char;
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    // SAFETY: never returns, and takes no address.
    unsafe { ExitProcess(3) }
}

/// Never run: the kernel reads this image's exports and does not start it.
#[no_mangle]
extern "efiapi" fn efi_main(_: *mut c_void, _: *mut c_void) -> usize {
    0
}

// ---- memory ----

#[no_mangle]
pub unsafe extern "C" fn crt_malloc(n: usize) -> *mut u8 {
    HeapAlloc(GetProcessHeap(), 0, n.max(1))
}

#[no_mangle]
pub unsafe extern "C" fn crt_calloc(count: usize, size: usize) -> *mut u8 {
    match count.checked_mul(size) {
        // The kernel's heap gives zeroed memory.
        Some(n) => crt_malloc(n),
        None => null_mut(),
    }
}

#[no_mangle]
pub unsafe extern "C" fn crt_realloc(p: *mut u8, n: usize) -> *mut u8 {
    if p.is_null() {
        return crt_malloc(n);
    }
    if n == 0 {
        crt_free(p);
        return null_mut();
    }
    HeapReAlloc(GetProcessHeap(), 0, p, n)
}

#[no_mangle]
pub unsafe extern "C" fn crt_free(p: *mut u8) {
    if !p.is_null() {
        HeapFree(GetProcessHeap(), 0, p);
    }
}

#[no_mangle]
pub unsafe extern "C" fn crt_memcpy(to: *mut u8, from: *const u8, n: usize) -> *mut u8 {
    core::ptr::copy_nonoverlapping(from, to, n);
    to
}

#[no_mangle]
pub unsafe extern "C" fn crt_memmove(to: *mut u8, from: *const u8, n: usize) -> *mut u8 {
    core::ptr::copy(from, to, n);
    to
}

#[no_mangle]
pub unsafe extern "C" fn crt_memset(to: *mut u8, v: c_int, n: usize) -> *mut u8 {
    core::ptr::write_bytes(to, v as u8, n);
    to
}

#[no_mangle]
pub unsafe extern "C" fn crt_memcmp(a: *const u8, b: *const u8, n: usize) -> c_int {
    let (a, b) = (core::slice::from_raw_parts(a, n), core::slice::from_raw_parts(b, n));
    a.iter().zip(b).find(|(x, y)| x != y).map_or(0, |(x, y)| *x as c_int - *y as c_int)
}

#[no_mangle]
pub unsafe extern "C" fn crt_memchr(p: *const u8, v: c_int, n: usize) -> *const u8 {
    core::slice::from_raw_parts(p, n).iter().position(|&b| b == v as u8).map_or(null(), |i| p.add(i))
}

// ---- strings ----

unsafe fn bytes<'a>(s: *const c_char) -> &'a [u8] {
    core::ffi::CStr::from_ptr(s).to_bytes()
}

#[no_mangle]
pub unsafe extern "C" fn crt_strlen(s: *const c_char) -> usize {
    bytes(s).len()
}

#[no_mangle]
pub unsafe extern "C" fn crt_strcmp(a: *const c_char, b: *const c_char) -> c_int {
    crt_strncmp(a, b, usize::MAX)
}

#[no_mangle]
pub unsafe extern "C" fn crt_strncmp(a: *const c_char, b: *const c_char, n: usize) -> c_int {
    for i in 0..n {
        let (x, y) = (*a.add(i) as u8, *b.add(i) as u8);
        if x != y || x == 0 {
            return x as c_int - y as c_int;
        }
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn crt_strcpy(to: *mut c_char, from: *const c_char) -> *mut c_char {
    let s = bytes(from);
    core::ptr::copy(from, to, s.len() + 1);
    to
}

#[no_mangle]
pub unsafe extern "C" fn crt_strncpy(to: *mut c_char, from: *const c_char, n: usize) -> *mut c_char {
    let s = bytes(from);
    let k = s.len().min(n);
    core::ptr::copy(from, to, k);
    core::ptr::write_bytes(to.add(k), 0, n - k);
    to
}

#[no_mangle]
pub unsafe extern "C" fn crt_strcat(to: *mut c_char, from: *const c_char) -> *mut c_char {
    crt_strcpy(to.add(crt_strlen(to)), from);
    to
}

#[no_mangle]
pub unsafe extern "C" fn crt_strchr(s: *const c_char, c: c_int) -> *const c_char {
    let all = core::slice::from_raw_parts(s as *const u8, crt_strlen(s) + 1);
    all.iter().position(|&b| b == c as u8).map_or(null(), |i| s.add(i))
}

#[no_mangle]
pub unsafe extern "C" fn crt_strrchr(s: *const c_char, c: c_int) -> *const c_char {
    let all = core::slice::from_raw_parts(s as *const u8, crt_strlen(s) + 1);
    all.iter().rposition(|&b| b == c as u8).map_or(null(), |i| s.add(i))
}

#[no_mangle]
pub unsafe extern "C" fn crt_strstr(s: *const c_char, find: *const c_char) -> *const c_char {
    let (h, n) = (bytes(s), bytes(find));
    if n.is_empty() {
        return s;
    }
    h.windows(n.len()).position(|w| w == n).map_or(null(), |i| s.add(i))
}

#[no_mangle]
pub unsafe extern "C" fn crt_strtol(s: *const c_char, end: *mut *const c_char, base: c_int) -> i32 {
    crt_strtoll(s, end, base).clamp(i32::MIN as i64, i32::MAX as i64) as i32
}

#[no_mangle]
pub unsafe extern "C" fn crt_strtoll(s: *const c_char, end: *mut *const c_char, base: c_int) -> i64 {
    let b = bytes(s);
    let mut i = b.iter().take_while(|c| c.is_ascii_whitespace()).count();
    let negative = b.get(i) == Some(&b'-');
    if matches!(b.get(i), Some(b'-' | b'+')) {
        i += 1;
    }
    let mut base = base as u32;
    let hex_prefix = b.get(i) == Some(&b'0') && matches!(b.get(i + 1), Some(b'x' | b'X'));
    if (base == 0 || base == 16) && hex_prefix && b.get(i + 2).is_some_and(u8::is_ascii_hexdigit) {
        (i, base) = (i + 2, 16);
    } else if base == 0 {
        base = if b.get(i) == Some(&b'0') { 8 } else { 10 };
    }
    if !(2..=36).contains(&base) {
        return 0;
    }
    let first = i;
    let mut v: i64 = 0;
    while let Some(d) = b.get(i).and_then(|&c| (c as char).to_digit(base)) {
        v = v.saturating_mul(base as i64).saturating_add(d as i64);
        i += 1;
    }
    if !end.is_null() {
        *end = s.add(if i == first { 0 } else { i });
    }
    if negative { -v } else { v }
}

#[no_mangle]
pub unsafe extern "C" fn crt_atoi(s: *const c_char) -> c_int {
    crt_strtol(s, null_mut(), 10)
}

// ---- sorting ----

type Compare = unsafe extern "C" fn(*const c_void, *const c_void) -> c_int;

/// Heapsort: in place, no extra memory, n log n at worst.
#[no_mangle]
pub unsafe extern "C" fn crt_qsort(base: *mut u8, n: usize, size: usize, compare: Compare) {
    if size == 0 || n < 2 {
        return;
    }
    let at = |i: usize| base.add(i * size);
    let swap = |i: usize, j: usize| core::ptr::swap_nonoverlapping(at(i), at(j), size);
    let less = |i: usize, j: usize| compare(at(i) as *const c_void, at(j) as *const c_void) < 0;
    let sift = |mut root: usize, end: usize| loop {
        let mut child = 2 * root + 1;
        if child >= end {
            break;
        }
        if child + 1 < end && less(child, child + 1) {
            child += 1;
        }
        if !less(root, child) {
            break;
        }
        swap(root, child);
        root = child;
    };
    for i in (0..n / 2).rev() {
        sift(i, n);
    }
    for end in (1..n).rev() {
        swap(0, end);
        sift(0, end);
    }
}

// ---- files ----

/// The runtime's FILE: a kernel32 handle, a byte pushed back, and whether it
/// reached its end. Programs only pass it back, so its layout is ours, but
/// its size is msvcrt's: MinGW programs find stdout as `&__iob_func()[1]`.
#[repr(C)]
pub struct File {
    handle: Handle,
    back: i32,
    eof: bool,
    _room: [u64; 4],
}
const _: () = assert!(core::mem::size_of::<File>() == 48);

const EOF: c_int = -1;
static mut STD: [File; 3] = [
    File { handle: 0, back: EOF, eof: false, _room: [0; 4] },
    File { handle: 0, back: EOF, eof: false, _room: [0; 4] },
    File { handle: 0, back: EOF, eof: false, _room: [0; 4] },
];

#[no_mangle]
pub unsafe extern "C" fn crt___acrt_iob_func(i: u32) -> *mut File {
    let std = &mut *addr_of_mut!(STD);
    let i = i.min(2);
    let f = &mut std[i as usize];
    if f.handle == 0 {
        f.handle = GetStdHandle((-10 - i as i32) as u32);
    }
    f
}

/// msvcrt's `__iob_func`: stdin, stdout and stderr, side by side.
#[no_mangle]
pub unsafe extern "C" fn crt___iob_func() -> *mut File {
    (0..3).for_each(|i| {
        crt___acrt_iob_func(i);
    });
    addr_of_mut!(STD) as *mut File
}

unsafe fn write(f: *mut File, b: &[u8]) -> bool {
    let mut done = 0;
    WriteFile((*f).handle, b.as_ptr(), b.len() as u32, &mut done, null_mut()) != 0 && done as usize == b.len()
}

#[no_mangle]
pub unsafe extern "C" fn crt_fopen(name: *const c_char, mode: *const c_char) -> *mut File {
    const READ: u32 = 0x8000_0000;
    const WRITE: u32 = 0x4000_0000;
    const CREATE_ALWAYS: u32 = 2;
    const OPEN_EXISTING: u32 = 3;
    const OPEN_ALWAYS: u32 = 4;
    let mode = bytes(mode);
    let plus = mode.contains(&b'+');
    let (access, disposition) = match mode.first() {
        Some(b'r') => (READ | if plus { WRITE } else { 0 }, OPEN_EXISTING),
        Some(b'w') => (WRITE | if plus { READ } else { 0 }, CREATE_ALWAYS),
        Some(b'a') => (WRITE | if plus { READ } else { 0 }, OPEN_ALWAYS),
        _ => return null_mut(),
    };
    let handle = CreateFileA(name, access, 0, null_mut(), disposition, 0, 0);
    if handle == -1 {
        return null_mut();
    }
    if mode[0] == b'a' {
        SetFilePointer(handle, 0, null_mut(), 2);
    }
    let f = crt_malloc(core::mem::size_of::<File>()) as *mut File;
    if f.is_null() {
        CloseHandle(handle);
        return null_mut();
    }
    f.write(File { handle, back: EOF, eof: false, _room: [0; 4] });
    f
}

#[no_mangle]
pub unsafe extern "C" fn crt_fclose(f: *mut File) -> c_int {
    let ok = CloseHandle((*f).handle) != 0;
    if !(*addr_of_mut!(STD)).as_ptr_range().contains(&(f as *const File)) {
        crt_free(f as *mut u8);
    }
    if ok { 0 } else { EOF }
}

#[no_mangle]
pub unsafe extern "C" fn crt_fflush(_: *mut File) -> c_int {
    0 // writes are not buffered
}

#[no_mangle]
pub unsafe extern "C" fn crt_fgetc(f: *mut File) -> c_int {
    if (*f).back != EOF {
        return core::mem::replace(&mut (*f).back, EOF);
    }
    // shortcut: a kernel call per byte; buffer reads once programs read large files this way.
    let (mut b, mut got) = (0u8, 0u32);
    if ReadFile((*f).handle, &mut b, 1, &mut got, null_mut()) == 0 || got == 0 {
        (*f).eof = true;
        return EOF;
    }
    b as c_int
}

#[no_mangle]
pub unsafe extern "C" fn crt_ungetc(c: c_int, f: *mut File) -> c_int {
    if c == EOF {
        return EOF;
    }
    (*f).back = c & 0xFF;
    (*f).eof = false;
    c
}

#[no_mangle]
pub unsafe extern "C" fn crt_fgets(s: *mut c_char, n: c_int, f: *mut File) -> *mut c_char {
    if n <= 0 {
        return null_mut();
    }
    let mut i = 0;
    while i + 1 < n as usize {
        let c = crt_fgetc(f);
        if c == EOF {
            break;
        }
        *s.add(i) = c as c_char;
        i += 1;
        if c == b'\n' as c_int {
            break;
        }
    }
    *s.add(i) = 0;
    if i == 0 { null_mut() } else { s }
}

#[no_mangle]
pub unsafe extern "C" fn crt_fread(to: *mut u8, size: usize, count: usize, f: *mut File) -> usize {
    let want = size.saturating_mul(count);
    let mut i = 0;
    while i < want {
        let c = crt_fgetc(f);
        if c == EOF {
            break;
        }
        *to.add(i) = c as u8;
        i += 1;
    }
    if size == 0 { 0 } else { i / size }
}

#[no_mangle]
pub unsafe extern "C" fn crt_fwrite(from: *const u8, size: usize, count: usize, f: *mut File) -> usize {
    let n = size.saturating_mul(count);
    if write(f, core::slice::from_raw_parts(from, n)) { count } else { 0 }
}

#[no_mangle]
pub unsafe extern "C" fn crt_fputs(s: *const c_char, f: *mut File) -> c_int {
    if write(f, bytes(s)) { 0 } else { EOF }
}

#[no_mangle]
pub unsafe extern "C" fn crt_fputc(c: c_int, f: *mut File) -> c_int {
    if write(f, &[c as u8]) { c & 0xFF } else { EOF }
}

#[no_mangle]
pub unsafe extern "C" fn crt_putchar(c: c_int) -> c_int {
    crt_fputc(c, crt___acrt_iob_func(1))
}

#[no_mangle]
pub unsafe extern "C" fn crt_puts(s: *const c_char) -> c_int {
    let out = crt___acrt_iob_func(1);
    if write(out, bytes(s)) && write(out, b"\n") { 0 } else { EOF }
}

#[no_mangle]
pub unsafe extern "C" fn crt_feof(f: *mut File) -> c_int {
    (*f).eof as c_int
}

// ---- printf ----

/// printf's arguments: on x64 Windows, a va_list points at 8-byte slots.
struct Args(*const u64);

impl Args {
    unsafe fn next(&mut self) -> u64 {
        let v = self.0.read_unaligned();
        self.0 = self.0.add(1);
        v
    }
}

#[derive(Default)]
struct Spec {
    left: bool,
    plus: bool,
    space: bool,
    alternate: bool,
    zero: bool,
    width: usize,
    precision: Option<usize>,
}

/// A width or precision: digits, or `*` for the next argument.
unsafe fn count(f: &[u8], i: &mut usize, args: &mut Args) -> Option<isize> {
    if f.get(*i) == Some(&b'*') {
        *i += 1;
        return Some(args.next() as i32 as isize);
    }
    let digits = f[*i..].iter().take_while(|c| c.is_ascii_digit()).count();
    let v = core::str::from_utf8(&f[*i..*i + digits]).ok()?.parse().ok();
    *i += digits;
    v
}

/// Format `format` with `args`, handing each piece to `out`.
unsafe fn format(format: *const c_char, mut args: Args, out: &mut dyn FnMut(&[u8])) {
    let f = bytes(format);
    let mut i = 0;
    while i < f.len() {
        let plain = f[i..].iter().position(|&c| c == b'%').unwrap_or(f.len() - i);
        out(&f[i..i + plain]);
        i += plain + 1;
        if i > f.len() {
            break;
        }
        let mut spec = Spec::default();
        while let Some(&c) = f.get(i) {
            match c {
                b'-' => spec.left = true,
                b'+' => spec.plus = true,
                b' ' => spec.space = true,
                b'#' => spec.alternate = true,
                b'0' => spec.zero = true,
                _ => break,
            }
            i += 1;
        }
        let width = count(f, &mut i, &mut args).unwrap_or(0);
        spec.left |= width < 0;
        spec.width = width.unsigned_abs();
        if f.get(i) == Some(&b'.') {
            i += 1;
            // A negative precision from `*` counts as none.
            spec.precision = Some(count(f, &mut i, &mut args).unwrap_or(0)).filter(|&p| p >= 0).map(|p| p as usize);
        }
        let (bits, wide) = length(f, &mut i);
        let Some(&conversion) = f.get(i) else { break };
        i += 1;
        if conversion == b's' && !wide {
            let p = args.next() as *const u8;
            let limit = spec.precision.unwrap_or(usize::MAX);
            let text = if p.is_null() { &b"(null)"[..6.min(limit)] } else { core::slice::from_raw_parts(p, (0..limit).take_while(|&k| *p.add(k) != 0).count()) };
            pad(out, &spec, b"", text);
            continue;
        }
        let mut text = Buffer::default();
        let prefix = convert(&mut text, &mut spec, conversion, bits, wide, &mut args);
        pad(out, &spec, prefix, text.bytes());
    }
}

/// The length letters: how many bits the argument has, and whether text is
/// wide. `long` is 32 bits on Windows.
fn length(f: &[u8], i: &mut usize) -> (u32, bool) {
    let (mut bits, mut wide) = (32, false);
    loop {
        match (f.get(*i), f.get(*i + 1), f.get(*i + 2)) {
            (Some(b'h'), Some(b'h'), _) => (bits, *i) = (8, *i + 2),
            (Some(b'h'), ..) => (bits, *i) = (16, *i + 1),
            (Some(b'l'), Some(b'l'), _) => (bits, *i) = (64, *i + 2),
            (Some(b'l' | b'w'), ..) => (wide, *i) = (true, *i + 1),
            (Some(b'z' | b'j' | b't' | b'L'), ..) => (bits, *i) = (64, *i + 1),
            (Some(b'I'), Some(b'6'), Some(b'4')) => (bits, *i) = (64, *i + 3),
            (Some(b'I'), Some(b'3'), Some(b'2')) => (bits, *i) = (32, *i + 3),
            (Some(b'I'), ..) => (bits, *i) = (64, *i + 1),
            _ => return (bits, wide),
        }
    }
}

/// One conversion other than narrow %s into `text`. Returns its sign or prefix.
unsafe fn convert(text: &mut Buffer, spec: &mut Spec, conversion: u8, bits: u32, wide: bool, args: &mut Args) -> &'static [u8] {
    let sign = |negative: bool, spec: &Spec| -> &'static [u8] {
        if negative {
            b"-"
        } else if spec.plus {
            b"+"
        } else if spec.space {
            b" "
        } else {
            b""
        }
    };
    let is_float = matches!(conversion, b'f' | b'F' | b'e' | b'E' | b'g' | b'G');
    if spec.precision.is_some() && !is_float {
        spec.zero = false;
    }
    match conversion {
        b'd' | b'i' => {
            let v = args.next();
            let v = match bits {
                8 => v as i8 as i64,
                16 => v as i16 as i64,
                32 => v as i32 as i64,
                _ => v as i64,
            };
            digits(text, v.unsigned_abs(), 10, false, spec.precision);
            sign(v < 0, spec)
        }
        b'u' | b'x' | b'X' | b'o' => {
            let v = args.next();
            let v = match bits {
                8 => v as u8 as u64,
                16 => v as u16 as u64,
                32 => v as u32 as u64,
                _ => v,
            };
            let base = match conversion {
                b'u' => 10,
                b'o' => 8,
                _ => 16,
            };
            digits(text, v, base, conversion == b'X', spec.precision);
            match conversion {
                b'x' if spec.alternate && v != 0 => b"0x",
                b'X' if spec.alternate && v != 0 => b"0X",
                b'o' if spec.alternate && v != 0 => b"0",
                _ => b"",
            }
        }
        b'p' => {
            digits(text, args.next(), 16, true, Some(16));
            b""
        }
        b'c' => {
            text.push(&[args.next() as u8]);
            b""
        }
        b's' | b'S' => {
            let p = args.next() as *const u16;
            let limit = spec.precision.unwrap_or(usize::MAX);
            if p.is_null() {
                text.push(&b"(null)"[..6.min(limit)]);
            }
            let mut k = 0;
            while !p.is_null() && k < limit {
                let c = p.add(k).read_unaligned();
                if c == 0 {
                    break;
                }
                text.push(&[if c < 256 { c as u8 } else { b'?' }]);
                k += 1;
            }
            let _ = wide;
            b""
        }
        b'f' | b'F' | b'e' | b'E' | b'g' | b'G' => {
            let v = f64::from_bits(args.next());
            float(text, v.abs(), conversion, spec.precision.unwrap_or(6), spec.alternate);
            spec.zero &= v.is_finite();
            sign(v.is_sign_negative() && !v.is_nan(), spec)
        }
        b'n' => {
            args.next(); // writing through %n is refused, as by Windows
            b""
        }
        b'%' => {
            text.push(b"%");
            b""
        }
        other => {
            text.push(&[b'%', other]);
            b""
        }
    }
}

fn pad(out: &mut dyn FnMut(&[u8]), spec: &Spec, prefix: &[u8], body: &[u8]) {
    let fill = spec.width.saturating_sub(prefix.len() + body.len());
    let spaces = |out: &mut dyn FnMut(&[u8]), n: usize| (0..n).for_each(|_| out(b" "));
    if spec.left {
        out(prefix);
        out(body);
        spaces(out, fill);
    } else if spec.zero {
        out(prefix);
        (0..fill).for_each(|_| out(b"0"));
        out(body);
    } else {
        spaces(out, fill);
        out(prefix);
        out(body);
    }
}

/// A number's text: no allocation; 420 bytes covers any double with %f.
struct Buffer {
    b: [u8; 420],
    n: usize,
}

impl Default for Buffer {
    fn default() -> Self {
        Buffer { b: [0; 420], n: 0 }
    }
}

impl Buffer {
    fn push(&mut self, s: &[u8]) {
        let k = s.len().min(self.b.len() - self.n);
        self.b[self.n..self.n + k].copy_from_slice(&s[..k]);
        self.n += k;
    }
    fn bytes(&self) -> &[u8] {
        &self.b[..self.n]
    }
}

impl core::fmt::Write for Buffer {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        self.push(s.as_bytes());
        Ok(())
    }
}

fn digits(out: &mut Buffer, mut v: u64, base: u64, upper: bool, precision: Option<usize>) {
    let set: &[u8] = if upper { b"0123456789ABCDEF" } else { b"0123456789abcdef" };
    let mut d = [0u8; 64];
    let mut n = 0;
    while v > 0 {
        d[n] = set[(v % base) as usize];
        v /= base;
        n += 1;
    }
    for _ in n..precision.unwrap_or(1).min(300) {
        out.push(b"0");
    }
    for k in (0..n).rev() {
        out.push(&d[k..k + 1]);
    }
}

/// %f, %e and %g of a number that is not negative, as C writes them.
fn float(out: &mut Buffer, v: f64, conversion: u8, precision: usize, alternate: bool) {
    use core::fmt::Write;
    let upper = conversion.is_ascii_uppercase();
    if !v.is_finite() {
        out.push(match (v.is_nan(), upper) {
            (true, false) => b"nan",
            (true, true) => b"NAN",
            (false, false) => b"inf",
            (false, true) => b"INF",
        });
        return;
    }
    let precision = precision.min(80);
    match conversion.to_ascii_lowercase() {
        b'f' => {
            let _ = write!(out, "{v:.precision$}");
            if alternate && precision == 0 {
                out.push(b".");
            }
        }
        b'e' => exponent(out, v, precision, upper),
        _ => {
            let p = precision.max(1);
            let mut e = Buffer::default();
            let _ = write!(e, "{v:.0$e}", p - 1);
            let x = power(e.bytes());
            let start = out.n;
            if x < p as i32 && x >= -4 {
                let _ = write!(out, "{v:.0$}", (p as i32 - 1 - x) as usize);
            } else {
                exponent(out, v, p - 1, upper);
            }
            if !alternate {
                trim_zeros(out, start);
            }
        }
    }
}

/// The power of ten in Rust's `{:e}` text, as in "1.5e-3".
fn power(text: &[u8]) -> i32 {
    let k = text.iter().position(|&c| c == b'e').map_or(text.len(), |k| k + 1);
    core::str::from_utf8(&text[k..]).ok().and_then(|s| s.parse().ok()).unwrap_or(0)
}

/// Like Rust's `{:e}`, but with C's exponent: a sign and two digits or more.
fn exponent(out: &mut Buffer, v: f64, precision: usize, upper: bool) {
    use core::fmt::Write;
    let mut e = Buffer::default();
    let _ = write!(e, "{v:.precision$e}");
    let text = e.bytes();
    let k = text.iter().position(|&c| c == b'e').unwrap_or(text.len());
    out.push(&text[..k]);
    let power = power(text);
    out.push(if upper { b"E" } else { b"e" });
    out.push(if power < 0 { b"-" } else { b"+" });
    let _ = write!(out, "{:02}", power.unsigned_abs());
}

/// %g drops zeros at the end of the fraction, and the point if nothing is left.
fn trim_zeros(out: &mut Buffer, start: usize) {
    let text = &out.b[start..out.n];
    let Some(point) = text.iter().position(|&c| c == b'.') else { return };
    let end = text.iter().position(|&c| c == b'e' || c == b'E').unwrap_or(text.len());
    let mut keep = end;
    while keep > point + 1 && text[keep - 1] == b'0' {
        keep -= 1;
    }
    if keep == point + 1 {
        keep = point;
    }
    let cut = end - keep;
    if cut > 0 {
        out.b.copy_within(start + end..out.n, start + keep);
        out.n -= cut;
    }
}

/// `__stdio_common_vfprintf`: printf, fprintf and vprintf in a /MD program.
#[no_mangle]
pub unsafe extern "C" fn crt___stdio_common_vfprintf(_options: u64, f: *mut File, text: *const c_char, _locale: *mut c_void, args: *const u64) -> c_int {
    let mut n = 0usize;
    let mut ok = true;
    // shortcut: a write per piece; gather into one write if output gets slow.
    format(text, Args(args), &mut |b| {
        ok &= b.is_empty() || write(f, b);
        n += b.len();
    });
    if ok { n as c_int } else { EOF }
}

/// `__stdio_common_vsprintf`: sprintf and snprintf. With the standard
/// snprintf option it returns the length the whole text needs; without, -1
/// when the text did not fit.
#[no_mangle]
pub unsafe extern "C" fn crt___stdio_common_vsprintf(options: u64, to: *mut c_char, room: usize, text: *const c_char, _locale: *mut c_void, args: *const u64) -> c_int {
    const STANDARD_SNPRINTF: u64 = 2;
    let mut n = 0usize;
    format(text, Args(args), &mut |b| {
        for &c in b {
            if !to.is_null() && n + 1 < room {
                *to.add(n) = c as c_char;
            }
            n += 1;
        }
    });
    if !to.is_null() && room > 0 {
        *to.add(n.min(room - 1)) = 0;
    }
    if n >= room && !to.is_null() && options & STANDARD_SNPRINTF == 0 {
        return -1;
    }
    n as c_int
}

/// MinGW's msvcrt printf family takes a va_list the same way.
#[no_mangle]
pub unsafe extern "C" fn crt_vfprintf(f: *mut File, text: *const c_char, args: *const u64) -> c_int {
    crt___stdio_common_vfprintf(0, f, text, null_mut(), args)
}

#[no_mangle]
pub unsafe extern "C" fn crt_vprintf(text: *const c_char, args: *const u64) -> c_int {
    crt_vfprintf(crt___acrt_iob_func(1), text, args)
}

#[no_mangle]
pub unsafe extern "C" fn crt_vsnprintf(to: *mut c_char, room: usize, text: *const c_char, args: *const u64) -> c_int {
    crt___stdio_common_vsprintf(2, to, room, text, null_mut(), args)
}

// MinGW's printf, fprintf, sprintf and snprintf take their arguments as
// varargs: put the ones in registers into the shadow space above the return
// address, beside those on the stack, and pass where they start as a va_list.
core::arch::global_asm!(
    ".globl crt_printf",
    "crt_printf:",
    "mov [rsp+16], rdx",
    "mov [rsp+24], r8",
    "mov [rsp+32], r9",
    "lea rdx, [rsp+16]",
    "sub rsp, 40",
    "call {vprintf}",
    "add rsp, 40",
    "ret",
    ".globl crt_fprintf",
    "crt_fprintf:",
    "mov [rsp+24], r8",
    "mov [rsp+32], r9",
    "lea r8, [rsp+24]",
    "sub rsp, 40",
    "call {vfprintf}",
    "add rsp, 40",
    "ret",
    ".globl crt_sprintf",
    "crt_sprintf:",
    "mov [rsp+24], r8",
    "mov [rsp+32], r9",
    "lea r9, [rsp+24]",
    "mov r8, rdx",
    "mov rdx, -1",
    "sub rsp, 40",
    "call {vsnprintf}",
    "add rsp, 40",
    "ret",
    ".globl crt_snprintf",
    "crt_snprintf:",
    "mov [rsp+32], r9",
    "lea r9, [rsp+32]",
    "sub rsp, 40",
    "call {vsnprintf}",
    "add rsp, 40",
    "ret",
    vprintf = sym crt_vprintf,
    vfprintf = sym crt_vfprintf,
    vsnprintf = sym crt_vsnprintf,
);

// ---- start and exit ----

static mut ARGC: c_int = 0;
static mut ARGV: *mut *mut c_char = null_mut();
static mut ENVIRON: [*mut c_char; 1] = [null_mut()];
static mut COMMODE: c_int = 0;
static mut AT_EXIT: [Init; 64] = [None; 64];
static mut AT_EXITS: usize = 0;
static mut EXCEPTION: [u64; 4] = [0; 4];

/// Split the command line into argv, as the C runtime does: spaces part
/// arguments, quotes keep spaces in one.
unsafe fn make_argv() {
    let line = bytes(GetCommandLineA());
    let copy = crt_malloc(line.len() + 1);
    let argv = crt_malloc(8 * (line.len() / 2 + 2)) as *mut *mut c_char;
    if copy.is_null() || argv.is_null() {
        ExitProcess(255);
    }
    let (mut n, mut at, mut i) = (0, 0, 0);
    while i < line.len() {
        while i < line.len() && line[i] == b' ' {
            i += 1;
        }
        if i == line.len() {
            break;
        }
        *argv.add(n) = copy.add(at) as *mut c_char;
        n += 1;
        let mut quoted = false;
        while i < line.len() && (quoted || line[i] != b' ') {
            if line[i] == b'"' {
                quoted = !quoted;
            } else {
                *copy.add(at) = line[i];
                at += 1;
            }
            i += 1;
        }
        *copy.add(at) = 0;
        at += 1;
    }
    *argv.add(n) = null_mut();
    (ARGC, ARGV) = (n as c_int, argv);
}

#[no_mangle]
pub unsafe extern "C" fn crt__configure_narrow_argv(_mode: c_int) -> c_int {
    make_argv();
    0
}

#[no_mangle]
pub unsafe extern "C" fn crt___p___argc() -> *mut c_int {
    addr_of_mut!(ARGC)
}

#[no_mangle]
pub unsafe extern "C" fn crt___p___argv() -> *mut *mut *mut c_char {
    addr_of_mut!(ARGV)
}

#[no_mangle]
pub unsafe extern "C" fn crt__get_initial_narrow_environment() -> *mut *mut c_char {
    addr_of_mut!(ENVIRON) as *mut *mut c_char
}

#[no_mangle]
pub unsafe extern "C" fn crt___p__commode() -> *mut c_int {
    addr_of_mut!(COMMODE)
}

/// Start-up calls and settings that need no work on IronMind: one text mode,
/// one locale, no math error handler, one kind of program.
#[no_mangle]
pub unsafe extern "C" fn crt__nothing() -> c_int {
    0
}

type Init = Option<unsafe extern "C" fn()>;
type InitE = Option<unsafe extern "C" fn() -> c_int>;

#[no_mangle]
pub unsafe extern "C" fn crt__initterm(mut at: *const Init, end: *const Init) {
    while at < end {
        if let Some(f) = *at {
            f();
        }
        at = at.add(1);
    }
}

#[no_mangle]
pub unsafe extern "C" fn crt__initterm_e(mut at: *const InitE, end: *const InitE) -> c_int {
    while at < end {
        if let Some(f) = *at {
            let r = f();
            if r != 0 {
                return r;
            }
        }
        at = at.add(1);
    }
    0
}

/// The table a module keeps its own exit functions in: first, last, end.
#[repr(C)]
pub struct OnExit {
    first: *mut Init,
    last: *mut Init,
    end: *mut Init,
}

#[no_mangle]
pub unsafe extern "C" fn crt__initialize_onexit_table(t: *mut OnExit) -> c_int {
    if t.is_null() {
        return -1;
    }
    t.write(OnExit { first: null_mut(), last: null_mut(), end: null_mut() });
    0
}

#[no_mangle]
pub unsafe extern "C" fn crt__register_onexit_function(t: *mut OnExit, f: Init) -> c_int {
    let t = &mut *t;
    if t.last == t.end {
        let used = if t.first.is_null() { 0 } else { t.last.offset_from(t.first) as usize };
        let room = (2 * used).max(8);
        let first = crt_realloc(t.first as *mut u8, 8 * room) as *mut Init;
        if first.is_null() {
            return -1;
        }
        (t.first, t.last, t.end) = (first, first.add(used), first.add(room));
    }
    t.last.write(f);
    t.last = t.last.add(1);
    0
}

#[no_mangle]
pub unsafe extern "C" fn crt__execute_onexit_table(t: *mut OnExit) -> c_int {
    let t = &mut *t;
    while !t.first.is_null() && t.last > t.first {
        t.last = t.last.sub(1);
        if let Some(f) = *t.last {
            f();
        }
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn crt__crt_atexit(f: Init) -> c_int {
    let n = AT_EXITS;
    match (*addr_of_mut!(AT_EXIT)).get_mut(n) {
        Some(slot) => {
            *slot = f;
            AT_EXITS = n + 1;
            0
        }
        None => -1,
    }
}

unsafe fn run_at_exit() {
    while AT_EXITS > 0 {
        AT_EXITS -= 1;
        if let Some(f) = (*addr_of_mut!(AT_EXIT))[AT_EXITS] {
            f();
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn crt_exit(code: c_int) -> ! {
    run_at_exit();
    ExitProcess(code as u32)
}

#[no_mangle]
pub unsafe extern "C" fn crt__exit(code: c_int) -> ! {
    ExitProcess(code as u32)
}

#[no_mangle]
pub unsafe extern "C" fn crt__cexit() {
    run_at_exit();
}

#[no_mangle]
pub unsafe extern "C" fn crt_abort() -> ! {
    ExitProcess(3)
}

/// Exceptions are not handled yet: the kernel ends a program that faults or
/// raises one, so the handler only says "not mine".
#[no_mangle]
pub unsafe extern "C" fn crt___C_specific_handler() -> c_int {
    1 // ExceptionContinueSearch
}

#[no_mangle]
pub unsafe extern "C" fn crt___current_exception() -> *mut c_void {
    addr_of_mut!(EXCEPTION) as *mut c_void
}
