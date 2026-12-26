//! Input devices, polled on every timer tick: serial bytes for the shell, and
//! PS/2 keyboard and mouse events for the desktop. In a virtual machine, the mouse
//! gives exact positions instead, through the "VMware mouse" that QEMU also has.
//! The pointer then follows the real one without being captured.

use crate::cpu::{inb, outb, Global};
use crate::{console, sched};
use core::arch::asm;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use ui::{Arrow, Event, Key};

const DATA: u16 = 0x60;
const COMMAND: u16 = 0x64;

struct Queue<T: Copy, const N: usize> {
    items: [T; N],
    head: usize,
    tail: usize,
}

impl<T: Copy, const N: usize> Queue<T, N> {
    const fn new(fill: T) -> Self {
        Queue { items: [fill; N], head: 0, tail: 0 }
    }
    fn is_empty(&self) -> bool {
        self.head == self.tail
    }
    fn is_full(&self) -> bool {
        self.tail - self.head == N
    }
    /// Drops the item when full.
    fn push(&mut self, item: T) {
        let _ = SINCE.compare_exchange(0, crate::cpu::uptime_micros(), Ordering::Relaxed, Ordering::Relaxed);
        if !self.is_full() {
            self.items[self.tail % N] = item;
            self.tail += 1;
        }
    }
    fn pop(&mut self) -> Option<T> {
        (!self.is_empty()).then(|| {
            self.head += 1;
            self.items[(self.head - 1) % N]
        })
    }
}

#[derive(Default)]
struct Ps2 {
    present: bool,
    shift: bool,
    alt: bool,
    ctrl: bool,
    caps: bool,
    /// The Windows key is held, and so far no other key with it.
    windows: bool,
    windows_alone: bool,
    /// The same for Caps Lock, which also works as a Windows key while it is held:
    /// the computer around a virtual machine keeps the real one for itself.
    caps_held: bool,
    caps_alone: bool,
    /// When either was last pressed or repeated, in ticks.
    windows_at: u64,
    /// The last byte announced a key from the extended set.
    extended: bool,
    packet: [u8; 3],
    filled: usize,
}

static SERIAL: Global<Queue<u8, 256>> = Global::new(Queue::new(0));
static SINCE: AtomicU64 = AtomicU64::new(0);
static EVENTS: Global<Queue<Event, 256>> = Global::new(Queue::new(Event::Key(Key::Enter)));
static PS2: Global<Ps2> = Global::new(Ps2 {
    present: false,
    shift: false,
    alt: false,
    ctrl: false,
    caps: false,
    windows: false,
    windows_alone: false,
    caps_held: false,
    caps_alone: false,
    windows_at: 0,
    extended: false,
    packet: [0; 3],
    filled: 0,
});

pub fn read_serial() -> Option<u8> {
    SERIAL.with(|q| q.pop())
}
pub fn has_serial() -> bool {
    SERIAL.with(|q| !q.is_empty())
}
/// Whether byte `b` waits, such as 3 for Ctrl+C.
pub fn serial_holds(b: u8) -> bool {
    SERIAL.with(|q| (q.head..q.tail).any(|i| q.items[i % 256] == b))
}
/// Take byte `b` and what came before it.
pub fn take_serial(b: u8) -> bool {
    SERIAL.with(|q| {
        let found = (q.head..q.tail).find(|&i| q.items[i % 256] == b);
        if let Some(i) = found {
            q.head = i + 1;
        }
        found.is_some()
    })
}
/// A PS/2 key code (set 1) from a USB keyboard, see `usb`.
pub fn usb_key(code: u8) {
    if let Some(k) = PS2.with(|p| p.key(code)) {
        EVENTS.with(|q| q.push(Event::Key(k)));
    }
}
/// A mouse event from a USB mouse.
pub fn usb_event(e: Event) {
    EVENTS.with(|q| q.push(e));
}
pub fn next_event() -> Option<Event> {
    EVENTS.with(|q| q.pop())
}
/// When the oldest event came that nobody has asked about, in microseconds, or 0.
pub fn waiting_since() -> u64 {
    SINCE.swap(0, Ordering::Relaxed)
}
pub fn has_event() -> bool {
    EVENTS.with(|q| !q.is_empty())
}

/// Wait until the controller accepts a byte, then send it.
fn send(port: u16, v: u8) {
    for _ in 0..100_000 {
        if inb(COMMAND) & 2 == 0 {
            break;
        }
    }
    outb(port, v);
}

fn receive() -> Option<u8> {
    (0..100_000).find(|_| inb(COMMAND) & 1 == 1).map(|_| inb(DATA))
}

/// Switch on the keyboard and mouse. Call with interrupts off.
pub fn init() {
    if inb(COMMAND) == 0xFF {
        return; // no PS/2 controller
    }
    while inb(COMMAND) & 1 == 1 {
        inb(DATA);
    }
    send(COMMAND, 0xA8); // enable the mouse port
    send(COMMAND, 0x20);
    let Some(config) = receive() else { return };
    // Both devices on, key codes translated to set 1, no interrupts.
    send(COMMAND, 0x60);
    send(DATA, config & !0x33 | 0x40);
    send(DATA, 0xF4); // keyboard: start reporting
    receive();
    for command in [0xF6, 0xF4] {
        // Mouse: default settings, start reporting.
        send(COMMAND, 0xD4);
        send(DATA, command);
        receive();
    }
    PS2.with(|p| p.present = true);
    start_vm_mouse();
}

static VM_MOUSE: AtomicBool = AtomicBool::new(false);
static VM_LAST: Global<(u16, u16, bool)> = Global::new((0, 0, false));

/// Ask the virtual machine something. Returns eax, ebx and ecx.
fn vm_call(command: u32, argument: u32) -> [u32; 4] {
    let (a, b, c, d): (u32, u64, u32, u32);
    // SAFETY: called only in a virtual machine, which answers on this port with numbers in
    // these registers. No command that is sent makes it write into memory.
    unsafe {
        // The compiler keeps rbx for itself.
        asm!(
            "xchg {b}, rbx", "in eax, dx", "xchg {b}, rbx",
            b = inout(reg) argument as u64 => b,
            inout("eax") 0x564D_5868u32 => a,
            inout("ecx") command => c,
            inout("edx") 0x5658 => d,
            options(nostack),
        );
    }
    [a, b as u32, c, d]
}

fn start_vm_mouse() {
    const COMMAND: u32 = 41;
    // Only a virtual machine answers with the same number.
    let virtual_machine = crate::cpu::cpuid(1)[2] >> 31 == 1;
    if !virtual_machine || vm_call(10, !0)[1] != 0x564D_5868 {
        return;
    }
    vm_call(COMMAND, 0x4541_4552); // enable
    let waiting = vm_call(40, 0)[0];
    if waiting == 0 || waiting >> 16 == 0xFFFF || vm_call(39, 1)[0] != 0x3442_554A {
        return;
    }
    vm_call(COMMAND, 0x5342_4152); // report positions, not movements
    VM_MOUSE.store(true, Ordering::Relaxed);
}

fn poll_vm_mouse() {
    for _ in 0..64 {
        let status = vm_call(40, 0)[0];
        if status >> 16 == 0xFFFF || status & 0xFFFF < 4 {
            break;
        }
        let [buttons, x, y, wheel] = vm_call(39, 4);
        if wheel != 0 {
            let steps = (wheel as i32).clamp(-8, 8) as i8;
            EVENTS.with(|q| q.push(Event::Wheel(steps)));
        }
        let now = (x.min(65535) as u16, y.min(65535) as u16, buttons & 0x20 != 0);
        let old = VM_LAST.with(|b| core::mem::replace(b, now));
        if old != now {
            EVENTS.with(|q| q.push(Event::MouseAt { x: now.0, y: now.1, left: now.2 }));
        }
    }
}

/// Take what the devices have. Whether that was something from the user.
pub fn poll() -> bool {
    let before = SERIAL.with(|q| q.tail) + EVENTS.with(|q| q.tail);
    for _ in 0..16 {
        // When the shell is busy, leave input in the port so that the sender waits.
        if SERIAL.with(|q| q.is_full()) {
            break;
        }
        let Some(b) = console::serial_read() else { break };
        SERIAL.with(|q| q.push(b));
    }
    if has_serial() {
        sched::wake(sched::SHELL);
    }
    crate::usb::poll();
    let vm_mouse = VM_MOUSE.load(Ordering::Relaxed);
    if vm_mouse {
        poll_vm_mouse();
    }
    PS2.with(|p| {
        if !p.present {
            return;
        }
        for _ in 0..64 {
            let status = inb(COMMAND);
            if status & 1 == 0 {
                break;
            }
            let b = inb(DATA);
            // Bit 5 marks mouse data.
            let event = if status & 0x20 != 0 { p.mouse(b) } else { p.key(b).map(Event::Key) };
            // The virtual machine repeats its mouse here, without positions.
            if let Some(e) = event.filter(|e| !vm_mouse || matches!(e, Event::Key(_))) {
                EVENTS.with(|q| q.push(e));
            }
        }
    });
    SERIAL.with(|q| q.tail) + EVENTS.with(|q| q.tail) != before
}

/// US layout, scancode set 1. Zero means no character.
const PLAIN: &[u8] = b"\0\x001234567890-=\x08\tqwertyuiop[]\n\0asdfghjkl;'`\0\\zxcvbnm,./\0*\0 ";
const SHIFTED: &[u8] = b"\0\0!@#$%^&*()_+\x08\tQWERTYUIOP{}\n\0ASDFGHJKL:\"~\0|ZXCVBNM<>?\0*\0 ";
const _: () = assert!(PLAIN.len() == 58 && SHIFTED.len() == 58);

/// A held key repeats, at the latest after this many ticks. One that is silent for
/// longer was let go without a word: the outer computer may keep that for itself.
const SILENT: u64 = 1000;

impl Ps2 {
    /// Is the Windows key held, or Caps Lock in its place? Another key stops its
    /// repeating, so each key that uses it counts as a sign of life.
    fn windows_held(&mut self) -> bool {
        let now = crate::sched::ticks();
        if now - self.windows_at > SILENT {
            (self.windows, self.caps_held) = (false, false);
        }
        let held = self.windows || self.caps_held;
        if held {
            self.windows_at = now;
        }
        held
    }

    fn key(&mut self, code: u8) -> Option<Key> {
        if code == 0xE0 {
            self.extended = true;
            return None;
        }
        if core::mem::take(&mut self.extended) {
            let held = self.windows_held();
            let arrow = |arrow: Arrow| match (held, self.shift, self.ctrl) {
                (true, true, _) => Some(Key::Shift(arrow)),
                (true, ..) => Some(Key::Snap(arrow)),
                (_, false, false) => Some(arrow.key()),
                (_, shift, ctrl) => Some(Key::Held { arrow, shift, ctrl }),
            };
            // The Windows key opens the launcher when it is let go, unless it was held for another key.
            if (0x47..=0x51).contains(&code) {
                (self.windows_alone, self.caps_alone) = (false, false);
            }
            return match code {
                0x48 => arrow(Arrow::Up),
                0x50 => arrow(Arrow::Down),
                0x4B => arrow(Arrow::Left),
                0x4D => arrow(Arrow::Right),
                0x47 => arrow(Arrow::Home),
                0x4F => arrow(Arrow::End),
                0x53 => Some(Key::Delete),
                0x1D | 0x9D => {
                    self.ctrl = code == 0x1D;
                    None
                }
                0x49 => arrow(Arrow::PageUp),
                0x51 => arrow(Arrow::PageDown),
                0x5B | 0x5C => {
                    // A held key repeats.
                    self.windows_alone |= !self.windows;
                    self.windows = true;
                    self.windows_at = crate::sched::ticks();
                    None
                }
                0xDB | 0xDC => {
                    self.windows = false;
                    core::mem::take(&mut self.windows_alone).then_some(Key::Menu)
                }
                0x1C => Some(Key::Enter),
                0x35 => Some(Key::Char('/')),
                _ => None,
            };
        }
        match code {
            0x3A => {
                self.caps_alone |= !self.caps_held;
                self.caps_held = true;
                self.windows_at = crate::sched::ticks();
                return None;
            }
            0xBA => {
                self.caps_held = false;
                self.caps ^= core::mem::take(&mut self.caps_alone);
                return None;
            }
            0x2A | 0x36 | 0x38 | 0x1D | 0x80.. => {}
            _ => {
                (self.windows_alone, self.caps_alone) = (false, false);
                if self.windows_held() {
                    return match *PLAIN.get(code as usize)? {
                        c @ (b' '..=b'~' | b'\n') => Some(Key::Super(c as char, self.shift)),
                        _ => None,
                    };
                }
            }
        }
        match code {
            0x2A | 0x36 if self.alt => {
                self.shift = true;
                return Some(Key::Layout);
            }
            0x38 if self.shift => {
                self.alt = true;
                return Some(Key::Layout);
            }
            0x2A | 0x36 => self.shift = true,
            0xAA | 0xB6 => self.shift = false,
            0x38 => self.alt = true,
            0xB8 => self.alt = false,
            0x1D => self.ctrl = true,
            0x9D => self.ctrl = false,
            0x01 => return Some(if self.ctrl { Key::Menu } else { Key::Escape }),
            0x3E if self.alt => return Some(Key::CloseWindow),
            0x0F if self.alt => return Some(Key::AltTab),
            _ => {
                let table = if self.shift { SHIFTED } else { PLAIN };
                return match *table.get(code as usize)? {
                    0 => None,
                    b's' | b'S' if self.ctrl => Some(Key::Save),
                    b if self.ctrl && b.is_ascii_alphabetic() => Some(Key::Ctrl(b.to_ascii_lowercase())),
                    b'/' | b' ' if self.ctrl => Some(Key::Ctrl(*table.get(code as usize)?)),
                    _ if self.ctrl => None,
                    b'\t' => Some(Key::Tab),
                    b'\n' => Some(Key::Enter),
                    8 => Some(Key::Backspace),
                    b if self.caps && b.is_ascii_alphabetic() => Some(Key::Char((b ^ 0x20) as char)),
                    b => Some(Key::Char(b as char)),
                };
            }
        }
        None
    }

    fn mouse(&mut self, b: u8) -> Option<Event> {
        // Bit 3 is always set in the first byte of a packet.
        if self.filled == 0 && b & 8 == 0 {
            return None;
        }
        self.packet[self.filled] = b;
        self.filled += 1;
        if self.filled < 3 {
            return None;
        }
        self.filled = 0;
        let [flags, x, y] = self.packet;
        if flags & 0xC0 != 0 {
            return None; // moved too far to count
        }
        // The flags hold the sign bits. The mouse counts upwards as positive.
        let dx = x as i16 - ((flags as i16) << 4 & 0x100);
        let dy = y as i16 - ((flags as i16) << 3 & 0x100);
        Some(Event::Mouse { dx, dy: -dy, left: flags & 1 != 0 })
    }
}
