//! AC97 sound card driver.
//!
//! The card plays a ring of 32 short buffers. The desktop fills the free ones a
//! few times per second, and nothing here needs an interrupt.

use crate::cpu::{self, inb, inl, inw, outb, outl, outw};
use crate::pci;
use core::ptr::addr_of_mut;
use core::sync::atomic::{fence, Ordering};

const BUFFERS: usize = 32;
/// Samples in one buffer. Each is stored for the left and the right side.
const SAMPLES: usize = 512;
/// Buffers to keep filled, nearly half a second.
const AHEAD: usize = 20;

// Mixer registers.
const MASTER_VOLUME: u16 = 0x02;
const PCM_VOLUME: u16 = 0x18;
const FEATURES: u16 = 0x28;
const FEATURES_ON: u16 = 0x2A;
const RATE: u16 = 0x2C;
// Registers of the output channel.
const LIST: u16 = 0x10;
const CURRENT: u16 = 0x14;
const LAST: u16 = 0x15;
const STATUS: u16 = 0x16;
const CONTROL: u16 = 0x1B;
const GLOBAL_CONTROL: u16 = 0x2C;
const GLOBAL_STATUS: u16 = 0x30;

/// The card only reaches the first 4 GB of memory, where the firmware loads the
/// kernel, so this is part of the kernel image.
#[repr(C, align(8))]
struct Memory {
    /// Address, and the length in single samples.
    list: [(u32, u32); BUFFERS],
    buffers: [[[i16; 2]; SAMPLES]; BUFFERS],
}
static mut MEMORY: Memory = Memory { list: [(0, 0); BUFFERS], buffers: [[[0; 2]; SAMPLES]; BUFFERS] };

pub struct Sound {
    mixer: u16,
    channel: u16,
    rate: u32,
    /// The buffer to fill next.
    next: usize,
}

impl Sound {
    /// Start the first sound card, if there is one. Call only once.
    pub fn start() -> Option<Self> {
        let card = pci::find(0x04_01_00, |d| d.read(0x10) & 1 == 1 && d.read(0x14) & 1 == 1)?;
        card.enable();
        let port = |reg| (card.read(reg) & 0xFFFC) as u16;
        let mut s = Sound { mixer: port(0x10), channel: port(0x14), rate: 48000, next: 0 };

        outl(s.channel + GLOBAL_CONTROL, 2); // end the reset
        if !cpu::wait(1_000_000, || inl(s.channel + GLOBAL_STATUS) & 0x100 != 0) {
            return None;
        }
        outw(s.mixer, 0); // default settings
        outw(s.mixer + MASTER_VOLUME, 0);
        outw(s.mixer + PCM_VOLUME, 0x0808);
        if inw(s.mixer + FEATURES) & 1 == 1 {
            // Fewer samples are enough for this music, and less work.
            outw(s.mixer + FEATURES_ON, inw(s.mixer + FEATURES_ON) | 1);
            outw(s.mixer + RATE, 22050);
            s.rate = inw(s.mixer + RATE) as u32;
        }
        // SAFETY: the only sound card's memory, before the card is on.
        unsafe {
            let m = addr_of_mut!(MEMORY);
            for i in 0..BUFFERS {
                let at = u32::try_from(addr_of_mut!((*m).buffers[i]) as usize).ok()?;
                (*m).list[i] = (at, 2 * SAMPLES as u32);
            }
            u32::try_from(m as usize).ok()?;
        }
        s.silence();
        Some(s)
    }

    /// Fill the free buffers and keep the card playing. Returns how many samples
    /// it still has to play.
    pub fn play(&mut self, fill: &mut dyn FnMut(u32, &mut [i16])) -> usize {
        let halted = inw(self.channel + STATUS) & 1 == 1;
        if halted {
            // Not started yet, or everything was played.
            self.silence();
        }
        let current = inb(self.channel + CURRENT) as usize;
        let mut waiting = (self.next + BUFFERS - current) % BUFFERS;
        while waiting < AHEAD {
            let mut sound = [0; SAMPLES];
            fill(self.rate, &mut sound);
            // SAFETY: the card is not at this buffer: it is at most AHEAD buffers behind.
            let buffer = unsafe { &mut *addr_of_mut!(MEMORY.buffers[self.next]) };
            for (both, s) in buffer.iter_mut().zip(sound) {
                *both = [s; 2];
            }
            self.next = (self.next + 1) % BUFFERS;
            waiting += 1;
        }
        fence(Ordering::SeqCst);
        outb(self.channel + LAST, ((self.next + BUFFERS - 1) % BUFFERS) as u8);
        if halted {
            outb(self.channel + CONTROL, 1);
        }
        waiting * SAMPLES
    }

    /// Stop at once and forget what was not played.
    pub fn silence(&mut self) {
        outb(self.channel + CONTROL, 0);
        outb(self.channel + CONTROL, 2); // reset the channel
        cpu::wait(10_000, || inb(self.channel + CONTROL) & 2 == 0);
        outl(self.channel + LIST, addr_of_mut!(MEMORY) as usize as u32);
        self.next = 0;
    }
}
