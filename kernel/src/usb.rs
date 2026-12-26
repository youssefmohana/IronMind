//! USB keyboards and mice, through the first xHCI controller.
//!
//! At boot every port with a device is reset and the device enumerated. Its
//! keyboard and mouse interfaces that speak the boot protocol, the simple
//! reports every PC firmware understands, are switched on, a combined receiver's
//! both. Reports are polled on every timer tick. Keys become PS/2 key codes, so
//! the keyboard code in `input` serves both kinds.
//!
//! shortcut: devices behind a hub, ones plugged in after boot, and other kinds
//! (storage, sound) are not seen; add hubs and hot-plug when real PCs need them.

use crate::cpu::{wait, Global};
use crate::{input, pci};
use alloc::alloc::{alloc_zeroed, Layout};
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;
use core::sync::atomic::{fence, Ordering};
use ui::Event;

const PAGE: usize = 4096;
/// Transfer request blocks in one ring, of 16 bytes each: one page.
const TRBS: usize = 256;
/// Bytes kept for each report, more than any boot device sends.
const REPORT: usize = 64;
/// Reports a device may have under way at once.
const QUEUED: usize = 16;
const TIMEOUT_US: u64 = 1_000_000;

// TRB types.
const NORMAL: u32 = 1;
const SETUP: u32 = 2;
const DATA: u32 = 3;
const STATUS: u32 = 4;
const LINK: u32 = 6;
const ENABLE_SLOT: u32 = 9;
const ADDRESS_DEVICE: u32 = 11;
const CONFIGURE_ENDPOINT: u32 = 12;
const EVALUATE_CONTEXT: u32 = 13;
const TRANSFER_EVENT: u32 = 32;
const COMMAND_DONE: u32 = 33;
const SUCCESS: u32 = 1;
const SHORT_PACKET: u32 = 13;

// Port status bits.
const CONNECTED: u32 = 1;
const ENABLED: u32 = 1 << 1;
const RESET: u32 = 1 << 4;
const RESET_DONE: u32 = 1 << 21;
/// Bits that keep their value when written back; the others clear or act on 1.
const PORT_KEEP: u32 = 0x0E01_C3E0;

/// Page-aligned, zeroed, and never freed.
fn pages(count: usize) -> Result<*mut u8, &'static str> {
    let layout = Layout::from_size_align(count * PAGE, PAGE).map_err(|_| "bad size")?;
    // SAFETY: the size is not zero.
    let p = unsafe { alloc_zeroed(layout) };
    if p.is_null() { Err("not enough memory for USB") } else { Ok(p) }
}

fn get(at: usize) -> u32 {
    // SAFETY: called with the controller's registers, or with pages that `pages` gave.
    unsafe { (at as *const u32).read_volatile() }
}
fn put(at: usize, v: u32) {
    // SAFETY: as in `get`.
    unsafe { (at as *mut u32).write_volatile(v) }
}
fn put64(at: usize, v: u64) {
    put(at, v as u32);
    put(at + 4, (v >> 32) as u32);
}

/// A ring the driver fills and the controller reads: commands or transfers.
struct Ring {
    trbs: *mut [u32; 4],
    index: usize,
    cycle: u32,
}

impl Ring {
    fn new() -> Result<Ring, &'static str> {
        let trbs: *mut [u32; 4] = pages(1)?.cast();
        let at = trbs as u64;
        // The last block leads back to the first and flips the cycle bit.
        // SAFETY: a page holds TRBS blocks.
        unsafe { trbs.add(TRBS - 1).write_volatile([at as u32, (at >> 32) as u32, 0, LINK << 10 | 1 << 1]) };
        Ok(Ring { trbs, index: 0, cycle: 1 })
    }
    fn address(&self) -> u64 {
        self.trbs as u64
    }
    /// Add a block; the cycle bit is added here. Returns where it went.
    fn push(&mut self, parameter: u64, status: u32, control: u32) -> u64 {
        // SAFETY: `index` stays below TRBS - 1.
        let at = unsafe { self.trbs.add(self.index) };
        unsafe {
            (&raw mut (*at)[0]).write_volatile(parameter as u32);
            (&raw mut (*at)[1]).write_volatile((parameter >> 32) as u32);
            (&raw mut (*at)[2]).write_volatile(status);
            // The controller owns the block once the cycle bit matches.
            fence(Ordering::SeqCst);
            (&raw mut (*at)[3]).write_volatile(control | self.cycle);
        }
        self.index += 1;
        if self.index == TRBS - 1 {
            // SAFETY: the last block of the page.
            let link = unsafe { &raw mut (*self.trbs.add(TRBS - 1))[3] };
            unsafe { link.write_volatile(LINK << 10 | 1 << 1 | self.cycle) };
            self.index = 0;
            self.cycle ^= 1;
        }
        at as u64
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Keyboard,
    Mouse,
}

/// One keyboard or mouse interface, with its interrupt endpoint.
struct Device {
    slot: u32,
    port: u32,
    kind: Kind,
    /// Device context index of the endpoint, also its doorbell target.
    dci: u32,
    packet: u32,
    ring: Ring,
    /// `REPORT` bytes for each place in the ring.
    buffers: *mut u8,
    last: [u8; 8],
    reports: u64,
}

struct Xhci {
    operational: usize,
    doorbells: usize,
    interrupter: usize,
    /// Bytes per context: 32, or 64 on some controllers.
    context: usize,
    ports: u32,
    slots: *mut u64,
    commands: Ring,
    events: *mut [u32; 4],
    event_index: usize,
    event_cycle: u32,
    devices: Vec<Device>,
}

// Only reached through the USB lock.
// SAFETY: see above.
unsafe impl Send for Xhci {}

static USB: Global<Option<Xhci>> = Global::new(None);

/// Start the first xHCI controller and its keyboards and mice. Returns how
/// many keyboards and mice it found, or why it could not start. Call at boot,
/// with interrupts off.
pub fn init() -> Result<Option<(usize, usize)>, &'static str> {
    // Class 0C (serial bus), subclass 03 (USB), interface 30 (xHCI).
    let Some(d) = pci::find(0x0C_03_30, |d| d.read(0x10) & 1 == 0) else { return Ok(None) };
    d.enable();
    let low = d.read(0x10);
    let high = if low >> 1 & 3 == 2 { d.read(0x14) } else { 0 };
    let base = (high as usize) << 32 | (low & !0xF) as usize;
    let mut x = Xhci::start(base)?;
    for port in 1..=x.ports {
        // A device that fails is left alone; the others still work.
        if let Err(e) = x.attach(port) {
            crate::log!("[usb] port {port}: {e}");
        }
    }
    for i in 0..x.devices.len() {
        x.listen(i);
    }
    let count = |k| x.devices.iter().filter(|d| d.kind == k).count();
    let found = (count(Kind::Keyboard), count(Kind::Mouse));
    USB.with(|u| *u = Some(x));
    Ok(Some(found))
}

/// Take the reports that came in. On every timer tick, on core 0.
pub fn poll() {
    USB.with(|u| {
        if let Some(x) = u {
            x.poll();
        }
    });
}

/// A line for each keyboard and mouse, for `lsusb`.
pub fn describe() -> String {
    USB.with(|u| {
        let Some(x) = u else { return "no USB controller\n".into() };
        let mut out = String::new();
        for d in &x.devices {
            let kind = if d.kind == Kind::Keyboard { "keyboard" } else { "mouse" };
            let _ = writeln!(out, "port {:>2}  slot {:>2}  {kind:<8}  {} reports", d.port, d.slot, d.reports);
        }
        if out.is_empty() {
            out = "no USB keyboard or mouse\n".into();
        }
        out
    })
}

impl Xhci {
    fn start(base: usize) -> Result<Xhci, &'static str> {
        let operational = base + (get(base) & 0xFF) as usize;
        let structure = get(base + 0x04);
        let parameters = get(base + 0x10);
        take_from_firmware(base, parameters);
        // Stop, then reset.
        put(operational, get(operational) & !1);
        wait(TIMEOUT_US, || get(operational + 4) & 1 == 1);
        put(operational, 1 << 1);
        if !wait(TIMEOUT_US, || get(operational) & 1 << 1 == 0 && get(operational + 4) & 1 << 11 == 0) {
            return Err("the controller did not reset");
        }
        let slots: *mut u64 = pages(1)?.cast();
        if parameters & 1 == 0 && slots as u64 >> 32 != 0 {
            return Err("the controller cannot reach memory above 4 GB");
        }
        let scratch = get(base + 0x08);
        let scratch = (scratch >> 27 & 0x1F | (scratch >> 21 & 0x1F) << 5) as usize;
        if scratch > 0 {
            // Memory the controller keeps for itself, listed in slot 0.
            let list: *mut u64 = pages(1)?.cast();
            for i in 0..scratch.min(PAGE / 8) {
                // SAFETY: `i` is below the 512 entries of a page.
                unsafe { list.add(i).write(pages(1)? as u64) };
            }
            // SAFETY: entry 0 of the slots' page.
            unsafe { slots.write(list as u64) };
        }
        let commands = Ring::new()?;
        let events: *mut [u32; 4] = pages(1)?.cast();
        let table: *mut u64 = pages(1)?.cast();
        // SAFETY: the table's page holds far more.
        unsafe {
            table.write(events as u64);
            table.add(1).write(TRBS as u64);
        }
        let interrupter = base + (get(base + 0x18) & !0x1F) as usize + 0x20;
        put(interrupter + 0x08, 1);
        put64(interrupter + 0x18, events as u64);
        put64(interrupter + 0x10, table as u64);
        put(operational + 0x38, structure & 0xFF);
        put64(operational + 0x30, slots as u64);
        put64(operational + 0x18, commands.address() | 1);
        put(operational, 1);
        if !wait(TIMEOUT_US, || get(operational + 4) & 1 == 0) {
            return Err("the controller did not start");
        }
        let x = Xhci {
            operational,
            doorbells: base + (get(base + 0x14) & !3) as usize,
            interrupter,
            context: if parameters & 1 << 2 != 0 { 64 } else { 32 },
            ports: structure >> 24,
            slots,
            commands,
            events,
            event_index: 0,
            event_cycle: 1,
            devices: Vec::new(),
        };
        // Give connected devices a moment to show up on their ports.
        wait(100_000, || false);
        Ok(x)
    }

    fn port(&self, port: u32) -> usize {
        self.operational + 0x400 + 0x10 * (port as usize - 1)
    }

    /// The next event, if the controller has written one.
    fn event(&mut self) -> Option<[u32; 4]> {
        // SAFETY: `event_index` stays below TRBS. The controller writes a block and then its cycle
        // bit, so every read is a real one.
        let at = unsafe { self.events.add(self.event_index) };
        let control = unsafe { (&raw const (*at)[3]).read_volatile() };
        if control & 1 != self.event_cycle {
            return None;
        }
        fence(Ordering::SeqCst);
        // SAFETY: as above.
        let e = unsafe { at.read_volatile() };
        self.event_index += 1;
        if self.event_index == TRBS {
            self.event_index = 0;
            self.event_cycle ^= 1;
        }
        // Tell the controller how far events were read, and clear its busy bit.
        // SAFETY: as above.
        let next = unsafe { self.events.add(self.event_index) } as u64;
        put64(self.interrupter + 0x18, next | 1 << 3);
        Some(e)
    }

    /// Wait for the event that `wanted` accepts; others are dropped.
    fn wait_for(&mut self, wanted: impl Fn(&[u32; 4]) -> bool) -> Result<[u32; 4], &'static str> {
        let mut found = None;
        wait(TIMEOUT_US, || {
            while let Some(e) = self.event() {
                if wanted(&e) {
                    found = Some(e);
                    return true;
                }
            }
            false
        });
        let e = found.ok_or("no answer from the controller")?;
        match e[2] >> 24 {
            SUCCESS | SHORT_PACKET => Ok(e),
            _ => Err("the controller refused"),
        }
    }

    fn command(&mut self, parameter: u64, control: u32) -> Result<[u32; 4], &'static str> {
        let at = self.commands.push(parameter, 0, control);
        put(self.doorbells, 0);
        self.wait_for(|e| e[3] >> 10 & 63 == COMMAND_DONE && (e[0] as u64 | (e[1] as u64) << 32) == at)
    }

    /// A request on a device's control endpoint: request type, request, value,
    /// index and length, reading into `buffer` if the length is not 0.
    fn control(&mut self, slot: u32, ring: &mut Ring, request: [u16; 5], buffer: u64) -> Result<(), &'static str> {
        let [kind, number, value, index, length] = request;
        let setup = kind as u64 | (number as u64) << 8 | (value as u64) << 16 | (index as u64) << 32 | (length as u64) << 48;
        let reading = kind & 0x80 != 0;
        let transfer = if length == 0 { 0 } else if reading { 3 } else { 2 };
        ring.push(setup, 8, SETUP << 10 | 1 << 6 | transfer << 16);
        if length > 0 {
            ring.push(buffer, length as u32, DATA << 10 | (reading as u32) << 16);
        }
        let last = ring.push(0, 0, STATUS << 10 | 1 << 5 | ((length == 0 || !reading) as u32) << 16);
        put(self.doorbells + 4 * slot as usize, 1);
        self.wait_for(|e| e[3] >> 10 & 63 == TRANSFER_EVENT && (e[0] as u64 | (e[1] as u64) << 32) == last)?;
        Ok(())
    }

    /// Reset a port, give its device an address, and switch on its keyboards and mice.
    fn attach(&mut self, port: u32) -> Result<(), &'static str> {
        let at = self.port(port);
        if get(at) & CONNECTED == 0 {
            return Ok(());
        }
        // USB 3 ports enable themselves; USB 2 ports need a reset first.
        if get(at) & ENABLED == 0 {
            put(at, get(at) & PORT_KEEP | RESET);
            wait(500_000, || get(at) & RESET_DONE != 0);
            put(at, get(at) & PORT_KEEP | RESET_DONE);
            if get(at) & ENABLED == 0 {
                return Err("did not come up after a reset");
            }
        }
        let speed = get(at) >> 10 & 15;
        let slot = self.command(0, ENABLE_SLOT << 10)?[3] >> 24;
        let input = pages(1)? as usize;
        let device = pages(1)?;
        // SAFETY: `slot` is a byte, and the page holds 512 entries.
        unsafe { self.slots.add(slot as usize).write(device as u64) };
        let mut ep0 = Ring::new()?;
        // Low, full, high and super speed start with these packet sizes.
        let packet = match speed {
            1 | 2 => 8,
            3 => 64,
            _ => 512,
        };
        let c = self.context;
        put(input + 4, 0b11);
        put(input + c, speed << 20 | 1 << 27);
        put(input + c + 4, port << 16);
        put(input + 2 * c + 4, 3 << 1 | 4 << 3 | packet << 16);
        put64(input + 2 * c + 8, ep0.address() | 1);
        put(input + 2 * c + 16, 8);
        self.command(input as u64, ADDRESS_DEVICE << 10 | slot << 24)?;

        let buffer = pages(1)?;
        // SAFETY: `buffer` is a page, and `n` is 8, 9, or at most PAGE. `control` waits for the
        // device to be done with it.
        let bytes = |n: usize| unsafe { core::slice::from_raw_parts(buffer, n) };
        self.control(slot, &mut ep0, [0x80, 6, 0x0100, 0, 8], buffer as u64)?;
        let size = bytes(8)[7] as u32;
        let real = if speed >= 4 { 1 << size } else { size };
        if real != packet && real > 0 {
            put(input + 4, 0b10);
            put(input + 2 * c + 4, 3 << 1 | 4 << 3 | real << 16);
            self.command(input as u64, EVALUATE_CONTEXT << 10 | slot << 24)?;
        }
        self.control(slot, &mut ep0, [0x80, 6, 0x0200, 0, 9], buffer as u64)?;
        let total = u16::from_le_bytes([bytes(9)[2], bytes(9)[3]]).min(PAGE as u16);
        self.control(slot, &mut ep0, [0x80, 6, 0x0200, 0, total], buffer as u64)?;
        let config = bytes(total as usize);
        let found = boot_interfaces(config);
        if found.is_empty() {
            return Ok(());
        }

        // One endpoint for each interface, in one command.
        // SAFETY: `input` is a page that only this function has.
        unsafe { core::ptr::write_bytes(input as *mut u8, 0, PAGE) };
        let mut added = 1u32;
        let mut devices = Vec::new();
        for &(interface, kind, address, size, interval) in &found {
            let dci = (address as u32 & 15) * 2 + 1;
            let ring = Ring::new()?;
            // Periods count in 125 µs steps, as a power of two.
            let period = if speed >= 3 { interval.clamp(1, 16) as u32 - 1 } else { (interval.max(1) as u32 * 8).ilog2().clamp(3, 10) };
            let e = input + (dci as usize + 1) * c;
            put(e, period << 16);
            put(e + 4, 3 << 1 | 7 << 3 | (size as u32) << 16);
            put64(e + 8, ring.address() | 1);
            put(e + 16, size as u32 | (size as u32) << 16);
            added |= 1 << dci;
            let buffers = pages(TRBS * REPORT / PAGE)?;
            devices.push((interface, Device { slot, port, kind, dci, packet: size as u32, ring, buffers, last: [0; 8], reports: 0 }));
        }
        let entries = 31 - added.leading_zeros();
        put(input + 4, added);
        put(input + c, speed << 20 | entries << 27);
        put(input + c + 4, port << 16);
        let value = config[5] as u16;
        self.command(input as u64, CONFIGURE_ENDPOINT << 10 | slot << 24)?;
        self.control(slot, &mut ep0, [0x00, 9, value, 0, 0], 0)?;
        for (interface, d) in devices {
            // Boot reports, and only when something changes. Some devices
            // refuse one of these and still work.
            let _ = self.control(slot, &mut ep0, [0x21, 0x0B, 0, interface as u16, 0], 0);
            let _ = self.control(slot, &mut ep0, [0x21, 0x0A, 0, interface as u16, 0], 0);
            crate::log!("[usb] {} on port {port}", if d.kind == Kind::Keyboard { "keyboard" } else { "mouse" });
            self.devices.push(d);
        }
        Ok(())
    }

    /// Queue a report for device `i`, in the next place of its ring.
    fn queue(&mut self, i: usize) {
        let d = &mut self.devices[i];
        let buffer = d.buffers as u64 + (d.ring.index * REPORT) as u64;
        d.ring.push(buffer, d.packet.min(REPORT as u32), NORMAL << 10 | 1 << 5 | 1 << 2);
    }

    fn listen(&mut self, i: usize) {
        for _ in 0..QUEUED {
            self.queue(i);
        }
        let d = &self.devices[i];
        put(self.doorbells + 4 * d.slot as usize, d.dci);
    }

    fn poll(&mut self) {
        for _ in 0..64 {
            let Some(e) = self.event() else { break };
            if e[3] >> 10 & 63 != TRANSFER_EVENT {
                continue;
            }
            let (slot, dci) = (e[3] >> 24, e[3] >> 16 & 31);
            let Some(i) = self.devices.iter().position(|d| d.slot == slot && d.dci == dci) else { continue };
            let d = &mut self.devices[i];
            let place = ((e[0] as u64 | (e[1] as u64) << 32).wrapping_sub(d.ring.address()) / 16) as usize;
            if matches!(e[2] >> 24, SUCCESS | SHORT_PACKET) && place < TRBS {
                let length = d.packet.min(REPORT as u32).saturating_sub(e[2] & 0xFF_FFFF) as usize;
                // SAFETY: `place` is below TRBS and `length` at most REPORT, and there are TRBS ×
                // REPORT bytes.
                let report = unsafe { core::slice::from_raw_parts(d.buffers.add(place * REPORT), length) };
                d.reports += 1;
                match d.kind {
                    Kind::Keyboard => keyboard(&mut d.last, report),
                    Kind::Mouse => mouse(report),
                }
            }
            // shortcut: an endpoint that fails stays stopped; reset it if real devices need that.
            self.queue(i);
            let d = &self.devices[i];
            put(self.doorbells + 4 * d.slot as usize, d.dci);
        }
    }
}

/// Ask the firmware to give up the controller, if it says it owns it.
fn take_from_firmware(base: usize, parameters: u32) {
    let mut at = (parameters >> 16) as usize * 4;
    while at != 0 {
        let cap = base + at;
        let head = get(cap);
        if head & 0xFF == 1 {
            put(cap, head | 1 << 24);
            wait(TIMEOUT_US, || get(cap) & 1 << 16 == 0);
            // No more interrupts to the firmware for USB events.
            put(cap + 4, get(cap + 4) & !0xE011);
            return;
        }
        let next = (head >> 8 & 0xFF) as usize * 4;
        at = if next == 0 { 0 } else { at + next };
    }
}

/// The boot keyboard and mouse interfaces in a configuration descriptor, with
/// their first interrupt IN endpoint: interface, kind, address, packet size, interval.
fn boot_interfaces(config: &[u8]) -> Vec<(u8, Kind, u8, u16, u8)> {
    let mut found = Vec::new();
    let mut current = None;
    let mut at = 0;
    while at + 2 <= config.len() {
        let (length, kind) = (config[at] as usize, config[at + 1]);
        if length < 2 || at + length > config.len() {
            break;
        }
        let d = &config[at..at + length];
        match kind {
            4 if length >= 9 => {
                current = match (d[5], d[6], d[7]) {
                    (3, 1, 1) => Some((d[2], Kind::Keyboard)),
                    (3, 1, 2) => Some((d[2], Kind::Mouse)),
                    _ => None,
                };
            }
            5 if length >= 7 && d[2] & 0x80 != 0 && d[3] & 3 == 3 => {
                if let Some((interface, k)) = current.take() {
                    found.push((interface, k, d[2], u16::from_le_bytes([d[4], d[5]]) & 0x7FF, d[6]));
                }
            }
            _ => {}
        }
        at += length;
    }
    found
}

/// PS/2 key codes (set 1) for USB key numbers below 0x59; 0xE0.. marks the
/// extended set, 0 a key without one.
const CODES: [u16; 0x59] = {
    let mut t = [0u16; 0x59];
    let letters = *b"\x1E\x30\x2E\x20\x12\x21\x22\x23\x17\x24\x25\x26\x32\x31\x18\x19\x10\x13\x1F\x14\x16\x2F\x11\x2D\x15\x2C";
    let mut i = 0;
    while i < 26 {
        t[4 + i] = letters[i] as u16;
        i += 1;
    }
    // 1 to 9, then 0; F1 to F10.
    let mut i = 0;
    while i < 10 {
        t[0x1E + i] = 2 + i as u16;
        t[0x3A + i] = 0x3B + i as u16;
        i += 1;
    }
    let rest: [(usize, u16); 31] = [
        (0x28, 0x1C), (0x29, 0x01), (0x2A, 0x0E), (0x2B, 0x0F), (0x2C, 0x39), (0x2D, 0x0C), (0x2E, 0x0D),
        (0x2F, 0x1A), (0x30, 0x1B), (0x31, 0x2B), (0x32, 0x2B), (0x33, 0x27), (0x34, 0x28), (0x35, 0x29),
        (0x36, 0x33), (0x37, 0x34), (0x38, 0x35), (0x39, 0x3A), (0x44, 0x57), (0x45, 0x58),
        (0x49, 0xE052), (0x4A, 0xE047), (0x4B, 0xE049), (0x4C, 0xE053), (0x4D, 0xE04F), (0x4E, 0xE051),
        (0x4F, 0xE04D), (0x50, 0xE04B), (0x51, 0xE050), (0x52, 0xE048), (0x58, 0xE01C),
    ];
    let mut i = 0;
    while i < rest.len() {
        t[rest[i].0] = rest[i].1;
        i += 1;
    }
    t
};

/// Control, Shift, Alt and Windows keys, left then right, by bit of the report's first byte.
const MODIFIERS: [u16; 8] = [0x1D, 0x2A, 0x38, 0xE05B, 0xE01D, 0x36, 0xE038, 0xE05C];

fn send(code: u16, pressed: bool) {
    if code >> 8 == 0xE0 {
        input::usb_key(0xE0);
    }
    input::usb_key(code as u8 | if pressed { 0 } else { 0x80 });
}

/// A boot keyboard report: modifiers, a reserved byte, then up to six keys held.
/// Each change from the last report becomes a key press or release.
fn keyboard(last: &mut [u8; 8], report: &[u8]) {
    if report.len() < 8 || report[2] == 1 {
        return; // too short, or too many keys at once
    }
    let mut now = [0u8; 8];
    now.copy_from_slice(&report[..8]);
    for bit in 0..8 {
        let (was, is) = (last[0] >> bit & 1, now[0] >> bit & 1);
        if was != is {
            send(MODIFIERS[bit], is == 1);
        }
    }
    let code = |k: u8| CODES.get(k as usize).copied().unwrap_or(0);
    for &k in last[2..].iter().filter(|&&k| k != 0 && !now[2..].contains(&k)) {
        if code(k) != 0 {
            send(code(k), false);
        }
    }
    for &k in now[2..].iter().filter(|&&k| k != 0 && !last[2..].contains(&k)) {
        if code(k) != 0 {
            send(code(k), true);
        }
    }
    *last = now;
}

/// A boot mouse report: buttons, then movement right and down.
fn mouse(report: &[u8]) {
    if report.len() < 3 {
        return;
    }
    let (dx, dy) = (report[1] as i8 as i16, report[2] as i8 as i16);
    input::usb_event(Event::Mouse { dx, dy, left: report[0] & 1 != 0 });
}
