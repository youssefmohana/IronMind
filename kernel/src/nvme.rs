//! NVMe disk driver.
//!
//! Completion is polled. Reads go straight into the caller's memory, up to
//! `DEPTH` commands at once behind one doorbell, because in a virtual machine
//! every doorbell is a trip to the host. Writes pass through a buffer owned by
//! the driver. The firmware's memory mapping is still in use, so addresses are
//! the same for CPU and disk.

use crate::cpu::wait;
use crate::pci;
use alloc::alloc::{alloc_zeroed, Layout};
use core::sync::atomic::{fence, Ordering};
use fs::{Disk, Error, Result, BLOCK};

const ENTRIES: u16 = 32;
const BUFFER_BLOCKS: usize = 32;
/// Read commands sent together.
const DEPTH: usize = 8;
/// Largest direct read in blocks; its page list fits in one page.
const DIRECT_BLOCKS: usize = 256;
const TIMEOUT_US: u64 = 10_000_000;

// Controller registers.
const CAP: usize = 0x00;
const CC: usize = 0x14;
const CSTS: usize = 0x1C;
const AQA: usize = 0x24;
const ASQ: usize = 0x28;
const ACQ: usize = 0x30;

struct Queue {
    id: usize,
    commands: *mut [u32; 16],
    completions: *mut [u32; 4],
    tail: u16,
    head: u16,
    /// Phase bit that marks a new completion in this pass over the ring.
    phase: u32,
}

pub struct Nvme {
    regs: usize,
    doorbell_stride: usize,
    admin: Queue,
    io: Queue,
    buffer: *mut u8,
    /// Addresses of the buffer's pages after the first.
    page_list: *mut u64,
    /// One page list for each direct read in flight.
    lists: *mut u64,
    /// Largest transfer in blocks, through the buffer and direct.
    max_blocks: usize,
    max_direct: usize,
    blocks: u64,
    /// Disk sectors per 4096-byte block.
    sectors: u64,
    has_cache: bool,
    /// Set after a timeout: the disk may still be using the buffer.
    dead: bool,
}

// Only reached through the storage lock.
// SAFETY: see above.
unsafe impl Send for Nvme {}

/// Page-aligned, zeroed, and never freed.
fn pages(count: usize) -> Option<*mut u8> {
    let layout = Layout::from_size_align(count * BLOCK, BLOCK).ok()?;
    // SAFETY: the size is not zero.
    let p = unsafe { alloc_zeroed(layout) };
    (!p.is_null()).then_some(p)
}

impl Queue {
    fn new(id: usize) -> Option<Self> {
        Some(Queue { id, commands: pages(1)?.cast(), completions: pages(1)?.cast(), tail: 0, head: 0, phase: 1 })
    }
}

/// Find the first NVMe controller and return its register address.
fn find() -> Option<usize> {
    let base = |d: pci::Device| {
        let low = d.read(0x10);
        let high = if low >> 1 & 3 == 2 { d.read(0x14) } else { 0 };
        if low & 1 == 1 { 0 } else { (high as usize) << 32 | (low & !0xF) as usize }
    };
    // Class 01 (storage), subclass 08 (non-volatile), interface 02 (NVMe).
    let d = pci::find(0x01_08_02, |d| base(d) != 0)?;
    d.enable();
    Some(base(d))
}

impl Nvme {
    /// Start the first NVMe disk. `Ok(None)` if there is none.
    pub fn start() -> core::result::Result<Option<Self>, &'static str> {
        let Some(regs) = find() else { return Ok(None) };
        let memory = "not enough memory for the disk driver";
        let mut d = Nvme {
            regs,
            doorbell_stride: 0,
            admin: Queue::new(0).ok_or(memory)?,
            io: Queue::new(1).ok_or(memory)?,
            buffer: pages(BUFFER_BLOCKS).ok_or(memory)?,
            page_list: pages(1).ok_or(memory)?.cast(),
            lists: pages(DEPTH).ok_or(memory)?.cast(),
            max_blocks: BUFFER_BLOCKS,
            max_direct: DIRECT_BLOCKS,
            blocks: 0,
            sectors: 1,
            has_cache: true,
            dead: false,
        };
        for i in 1..BUFFER_BLOCKS {
            // SAFETY: the list has a page, 512 entries.
            unsafe { d.page_list.add(i - 1).write((d.buffer as usize + i * BLOCK) as u64) };
        }

        let cap = d.reg(CAP) as u64 | (d.reg(CAP + 4) as u64) << 32;
        d.doorbell_stride = 4 << (cap >> 32 & 15);
        if cap >> 48 & 15 != 0 {
            return Err("the disk does not support 4096-byte pages");
        }
        if (cap & 0xFFFF) + 1 < ENTRIES as u64 {
            return Err("the disk's queues are too short");
        }
        let patience = ((cap >> 24 & 0xFF) + 1) * 500_000;

        // Reset: the firmware may have left it running.
        d.set_reg(CC, d.reg(CC) & !1);
        if !wait(patience, || d.reg(CSTS) & 1 == 0) {
            return Err("the disk did not stop");
        }
        let last = ENTRIES as u32 - 1;
        d.set_reg(AQA, last << 16 | last);
        for (reg, at) in [(ASQ, d.admin.commands as usize), (ACQ, d.admin.completions as usize)] {
            d.set_reg(reg, at as u32);
            d.set_reg(reg + 4, (at >> 32) as u32);
        }
        d.set_reg(CC, 4 << 20 | 6 << 16 | 1);
        if !wait(patience, || d.reg(CSTS) & 3 != 0) || d.reg(CSTS) & 2 != 0 {
            return Err("the disk did not start");
        }

        let failed = |_| "the disk rejected a setup command";
        let buffer = d.buffer as u64;
        // Identify the controller.
        d.run(false, 0x06, 0, buffer, 0, [1, 0, 0]).map_err(failed)?;
        // SAFETY: the buffer is far larger than the 4096 bytes that this answer has. `run` has seen
        // the disk finish.
        let max_transfer = unsafe { d.buffer.add(77).read() };
        if max_transfer != 0 {
            d.max_blocks = BUFFER_BLOCKS.min(1 << max_transfer.min(10));
            d.max_direct = DIRECT_BLOCKS.min(1 << max_transfer.min(10));
        }
        // SAFETY: as above.
        d.has_cache = unsafe { d.buffer.add(525).read() } & 1 == 1;
        // Identify namespace 1.
        d.run(false, 0x06, 1, buffer, 0, [0, 0, 0]).map_err(failed)?;
        // SAFETY: as above.
        let sectors = unsafe { (d.buffer as *const u64).read() };
        let format = unsafe { d.buffer.add(26).read() } & 15;
        // SAFETY: 16 formats of 4 bytes each end at 192.
        let layout = unsafe { (d.buffer.add(128 + 4 * format as usize) as *const u32).read() };
        let shift = layout >> 16 & 0xFF;
        if layout & 0xFFFF != 0 || !(9..=12).contains(&shift) {
            return Err("the disk uses an unsupported sector format");
        }
        d.sectors = 1 << (12 - shift);
        d.blocks = sectors / d.sectors;

        // Create the queue pair for reads and writes.
        let size = last << 16 | 1;
        let (commands, completions) = (d.io.commands as u64, d.io.completions as u64);
        d.run(false, 0x05, 0, completions, 0, [size, 1, 0]).map_err(failed)?;
        d.run(false, 0x01, 0, commands, 0, [size, 1 << 16 | 1, 0]).map_err(failed)?;
        Ok(Some(d))
    }

    fn reg(&self, at: usize) -> u32 {
        // SAFETY: `regs` is where the PCI settings say that the disk's registers are, and `at` is
        // one of the constants above.
        unsafe { ((self.regs + at) as *const u32).read_volatile() }
    }
    fn set_reg(&self, at: usize, v: u32) {
        // SAFETY: as in `reg`.
        unsafe { ((self.regs + at) as *mut u32).write_volatile(v) }
    }

    fn doorbell(&self, io: bool, completion: usize) -> *mut u32 {
        let q = if io { &self.io } else { &self.admin };
        (self.regs + 0x1000 + (2 * q.id + completion) * self.doorbell_stride) as *mut u32
    }

    /// Queue one command; `ring` sends it. `extra` becomes command words 10 to 12.
    fn submit(&mut self, io: bool, opcode: u32, namespace: u32, data: u64, data2: u64, extra: [u32; 3]) {
        let q = if io { &mut self.io } else { &mut self.admin };
        let mut c = [0u32; 16];
        c[0] = opcode | (q.tail as u32) << 16;
        c[1] = namespace;
        (c[6], c[7]) = (data as u32, (data >> 32) as u32);
        (c[8], c[9]) = (data2 as u32, (data2 >> 32) as u32);
        c[10..13].copy_from_slice(&extra);
        // SAFETY: `tail` stays below ENTRIES, which a page holds. The disk reads it only after
        // `ring`.
        unsafe { q.commands.add(q.tail as usize).write_volatile(c) };
        q.tail = (q.tail + 1) % ENTRIES;
    }

    fn ring(&mut self, io: bool) {
        let tail = if io { self.io.tail } else { self.admin.tail };
        fence(Ordering::SeqCst);
        // SAFETY: see `doorbell`: one of the disk's registers.
        unsafe { self.doorbell(io, 0).write_volatile(tail as u32) };
    }

    /// Wait for the next completion. After a timeout the disk is switched off.
    fn reap(&mut self, io: bool) -> Result<()> {
        let acknowledge = self.doorbell(io, 1);
        let q = if io { &mut self.io } else { &mut self.admin };
        // SAFETY: `head` stays below ENTRIES, which a page holds.
        let status = unsafe { &raw const (*q.completions.add(q.head as usize))[3] };
        let phase = q.phase;
        // SAFETY: as above; the disk may write it at any time, so every read is a real one.
        if !wait(TIMEOUT_US, || unsafe { status.read_volatile() } >> 16 & 1 == phase) {
            self.stop();
            return Err(Error::Disk);
        }
        fence(Ordering::SeqCst);
        // SAFETY: as above.
        let code = unsafe { status.read_volatile() } >> 17 & 0x7FF;
        q.head = (q.head + 1) % ENTRIES;
        if q.head == 0 {
            q.phase ^= 1;
        }
        // SAFETY: as in `ring`.
        unsafe { acknowledge.write_volatile(q.head as u32) };
        if code == 0 {
            Ok(())
        } else {
            Err(Error::Disk)
        }
    }

    /// A command did not finish. Switch the disk off, so that it cannot write
    /// into memory that its caller uses for something else from now on.
    fn stop(&mut self) {
        self.dead = true;
        self.set_reg(CC, self.reg(CC) & !1);
        if !wait(TIMEOUT_US, || self.reg(CSTS) & 1 == 0) {
            panic!("the disk stopped answering and could not be switched off");
        }
    }

    /// Run one command and wait for it.
    fn run(&mut self, io: bool, opcode: u32, namespace: u32, data: u64, data2: u64, extra: [u32; 3]) -> Result<()> {
        if self.dead {
            return Err(Error::Disk);
        }
        self.submit(io, opcode, namespace, data, data2, extra);
        self.ring(io);
        self.reap(io)
    }

    /// Where the disk finds the pages after the first of `len` bytes at `at`:
    /// none, the second page, or a list of them written to `list`.
    fn pages_after(at: u64, len: usize, list: *mut u64) -> u64 {
        let page = BLOCK as u64;
        let (next, end) = ((at / page + 1) * page, at + len as u64);
        if end <= next {
            0
        } else if end <= next + page {
            next
        } else {
            for (i, p) in (next..end).step_by(BLOCK).enumerate() {
                // SAFETY: `list` has a page, and callers send at most `max_direct` blocks, 512 at
                // most.
                unsafe { list.add(i).write(p) };
            }
            list as u64
        }
    }

    /// Read straight into `buf`, which the disk can reach at its own address.
    fn read_direct(&mut self, block: u64, buf: &mut [u8]) -> Result<()> {
        if self.dead {
            return Err(Error::Disk);
        }
        let step = self.max_direct * BLOCK;
        let mut block = block;
        for group in buf.chunks_mut(step * DEPTH) {
            let mut sent = 0;
            for (i, part) in group.chunks_mut(step).enumerate() {
                // SAFETY: there are DEPTH lists, and a group has at most as many parts.
                let (at, list) = (part.as_mut_ptr() as u64, unsafe { self.lists.add(i * BLOCK / 8) });
                let second = Self::pages_after(at, part.len(), list);
                let sector = block * self.sectors;
                let length = ((part.len() / BLOCK) as u64 * self.sectors - 1) as u32;
                self.submit(true, 2, 1, at, second, [sector as u32, (sector >> 32) as u32, length]);
                block += (part.len() / BLOCK) as u64;
                sent += 1;
            }
            self.ring(true);
            // Collect every answer before returning, even after an error.
            let mut result = Ok(());
            for _ in 0..sent {
                let r = self.reap(true);
                if self.dead {
                    return r;
                }
                result = result.and(r);
            }
            result?;
        }
        Ok(())
    }

    /// Move `count` blocks between the disk and the driver's buffer.
    fn transfer(&mut self, opcode: u32, block: u64, count: usize) -> Result<()> {
        if block.checked_add(count as u64).is_none_or(|end| end > self.blocks) {
            return Err(Error::Disk);
        }
        let first = self.buffer as u64;
        let second = match count {
            1 => 0,
            2 => first + BLOCK as u64,
            _ => self.page_list as u64,
        };
        let sector = block * self.sectors;
        let length = (count as u64 * self.sectors - 1) as u32;
        self.run(true, opcode, 1, first, second, [sector as u32, (sector >> 32) as u32, length])
    }
}

impl Disk for Nvme {
    fn blocks(&self) -> u64 {
        self.blocks
    }

    fn read(&mut self, block: u64, buf: &mut [u8]) -> Result<()> {
        if block.checked_add((buf.len() / BLOCK) as u64).is_none_or(|end| end > self.blocks) {
            return Err(Error::Disk);
        }
        // The disk needs addresses on 4-byte boundaries.
        if buf.as_ptr() as usize % 4 == 0 {
            return self.read_direct(block, buf);
        }
        let step = self.max_blocks;
        for (i, part) in buf.chunks_mut(step * BLOCK).enumerate() {
            self.transfer(2, block + (i * step) as u64, part.len() / BLOCK)?;
            // SAFETY: `part` is at most `max_blocks`, which the buffer holds.
            unsafe { core::ptr::copy_nonoverlapping(self.buffer, part.as_mut_ptr(), part.len()) };
        }
        Ok(())
    }

    fn write(&mut self, block: u64, buf: &[u8]) -> Result<()> {
        let step = self.max_blocks;
        for (i, part) in buf.chunks(step * BLOCK).enumerate() {
            // SAFETY: as in `read`.
            unsafe { core::ptr::copy_nonoverlapping(part.as_ptr(), self.buffer, part.len()) };
            self.transfer(1, block + (i * step) as u64, part.len() / BLOCK)?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<()> {
        if self.has_cache {
            self.run(true, 0, 1, 0, 0, [0; 3])
        } else {
            Ok(())
        }
    }
}
