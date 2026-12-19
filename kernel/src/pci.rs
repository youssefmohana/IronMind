//! Finding devices on the PCI bus.

use crate::cpu::{inl, outl};

#[derive(Clone, Copy)]
pub struct Device(u32);

impl Device {
    pub fn read(self, reg: u32) -> u32 {
        outl(0xCF8, self.0 | reg);
        inl(0xCFC)
    }
    fn write(self, reg: u32, v: u32) {
        outl(0xCF8, self.0 | reg);
        outl(0xCFC, v);
    }
    /// Allow register access, and transfers to memory by the device.
    pub fn enable(self) {
        // Writing zeros to the status half leaves it unchanged.
        self.write(4, self.read(4) & 0xFFFF | 0b111);
    }
}

/// The first device of a class (class, subclass and interface) that suits.
pub fn find(class: u32, suits: impl Fn(Device) -> bool) -> Option<Device> {
    let at = |bus: u32, dev: u32, func: u32| Device(1 << 31 | bus << 16 | dev << 11 | func << 8);
    for bus in 0..256 {
        for dev in 0..32 {
            if at(bus, dev, 0).read(0) as u16 == 0xFFFF {
                continue;
            }
            let functions = if at(bus, dev, 0).read(0x0C) >> 23 & 1 == 1 { 8 } else { 1 };
            for func in 0..functions {
                let d = at(bus, dev, func);
                if d.read(0) as u16 != 0xFFFF && d.read(8) >> 8 == class && suits(d) {
                    return Some(d);
                }
            }
        }
    }
    None
}

/// A line for each device, like `lspci`.
pub fn describe() -> alloc::string::String {
    use core::fmt::Write;
    let mut out = alloc::string::String::new();
    let at = |bus: u32, dev: u32, func: u32| Device(1 << 31 | bus << 16 | dev << 11 | func << 8);
    for bus in 0..256 {
        for dev in 0..32 {
            for func in 0..8 {
                let d = at(bus, dev, func);
                let id = d.read(0);
                if id as u16 == 0xFFFF {
                    if func == 0 {
                        break;
                    }
                    continue;
                }
                let class = d.read(8) >> 8;
                let name = match class >> 8 {
                    0x0100 => "SCSI storage",
                    0x0101 => "IDE storage",
                    0x0106 => "SATA storage",
                    0x0108 => "NVMe storage",
                    0x0200 => "Ethernet controller",
                    0x0300 => "VGA graphics",
                    0x0401 => "audio device",
                    0x0403 => "audio device",
                    0x0600 => "host bridge",
                    0x0601 => "ISA bridge",
                    0x0604 => "PCI bridge",
                    0x0680 => "bridge",
                    0x0C03 => "USB controller",
                    0x0C05 => "SMBus",
                    _ => "device",
                };
                let _ = writeln!(out, "{bus:02x}:{dev:02x}.{func} {name} [{:04x}:{:04x}]", id & 0xFFFF, id >> 16);
                if func == 0 && d.read(12) >> 16 & 0x80 == 0 {
                    break;
                }
            }
        }
    }
    out
}
