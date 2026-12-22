//! IronMind: boots from UEFI, then runs with no other OS underneath.

#![no_std]
#![no_main]

extern crate alloc;

mod apps;
mod chat;
mod console;
mod cpu;
mod desktop;
mod input;
mod interrupts;
mod jobs;
mod memory;
mod net;
mod nvme;
mod pci;
mod sched;
mod session;
mod shell;
mod smp;
mod sound;
mod storage;
mod usb;
mod user;
mod users;
mod win32;
mod win32_rt;
mod windows;

use console::{Framebuffer, CONSOLE};
use uefi::boot;
use uefi::prelude::*;
use uefi::proto::console::gop::{GraphicsOutput, PixelFormat};

#[entry]
fn main() -> Status {
    let screen = find_screen();
    let map = unsafe { boot::exit_boot_services(None) };
    cpu::irq_off();
    cpu::set_core(0);

    console::init(screen);
    println!("IronMind 0.6");
    // The desktop keeps four full-screen pixel buffers.
    let graphics = screen.map_or(0, |s| 4 * 4 * s.width * s.height);
    memory::init(&map, graphics);
    let low_page = smp::find_page(&map);
    core::mem::forget(map); // its memory belonged to the firmware
    cpu::init_fp();
    let avx2 = ai::simd::detect();
    interrupts::init();
    input::init();
    let helpers = smp::start(low_page);
    user::init(helpers as usize + 1);
    sched::init(screen.map(|_| desktop::task as extern "C" fn() -> !));
    sched::start_sessions(session::task);
    session::set_boot_clock(desktop::read_clock());
    println!(
        "{} MB for AI jobs, {} processor cores, {} vector math, {} MHz clock",
        memory::pool_usage().size >> 20,
        helpers + 1,
        if avx2 { "AVX2" } else { "SSE" },
        cpu::tsc_mhz()
    );
    if let Err(e) = storage::init() {
        println!("disk: {e}");
    }
    match storage::usage() {
        Ok((used, total)) => println!("disk: {} MB used of {} MB", used >> 20, total >> 20),
        Err(e) => println!("disk: {e}"),
    }
    match net::init() {
        Some(m) => println!("network: virtio card {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}", m[0], m[1], m[2], m[3], m[4], m[5]),
        None => println!("network: no card found"),
    }
    match usb::init() {
        Ok(Some((0, 0))) => println!("usb: no keyboard or mouse"),
        Ok(Some((keyboards, mice))) => println!("usb: {keyboards} keyboard(s), {mice} mouse(s)"),
        Ok(None) => {}
        Err(e) => println!("usb: {e}"),
    }
    users::setup();
    if users::start_user() != fs::ROOT {
        println!("shells start as guest: su <user> to sign in");
    }
    println!("Type 'help' for commands.\n");
    smp::join();
    cpu::irq_on();
    shell::run()
}

/// The largest screen the desktop draws on: 4K.
const MAX_SCREEN: (usize, usize) = (3840, 2160);
/// Firmware that starts below this is asked for its largest mode instead.
const LOW_SCREEN: (usize, usize) = (1280, 720);

fn find_screen() -> Option<Framebuffer> {
    let handle = boot::get_handle_for_protocol::<GraphicsOutput>().ok()?;
    let mut gop = boot::open_protocol_exclusive::<GraphicsOutput>(handle).ok()?;
    // The firmware starts in the screen's preferred mode: on a PC usually the panel's
    // own, in QEMU the one set with xres and yres. Some PCs start small, though.
    let (w, h) = gop.current_mode_info().resolution();
    if w < LOW_SCREEN.0 || h < LOW_SCREEN.1 {
        let usable = |m: &uefi::proto::console::gop::Mode| {
            let (w, h) = m.info().resolution();
            matches!(m.info().pixel_format(), PixelFormat::Bgr | PixelFormat::Rgb) && w <= MAX_SCREEN.0 && h <= MAX_SCREEN.1
        };
        if let Some(best) = gop.modes().filter(usable).max_by_key(|m| m.info().resolution().0 * m.info().resolution().1) {
            // If the firmware refuses, its own mode stays.
            let _ = gop.set_mode(&best);
        }
    }
    let mode = gop.current_mode_info();
    let bgr = match mode.pixel_format() {
        PixelFormat::Bgr => true,
        PixelFormat::Rgb => false,
        _ => return None,
    };
    let (width, height) = mode.resolution();
    let base = gop.frame_buffer().as_mut_ptr().cast();
    Some(Framebuffer { base, width, height, stride: mode.stride(), bgr })
}

/// Report an error the kernel cannot recover from, and stop.
pub fn fatal(args: core::fmt::Arguments) -> ! {
    cpu::irq_off();
    interrupts::stop_others();
    unsafe { CONSOLE.force_unlock() };
    console::reclaim_screen();
    println!("\nKERNEL HALTED: {args}");
    cpu::halt()
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    // With interrupts on, no kernel lock is held, so only the job is at fault.
    if cpu::irqs_enabled() && sched::job_at_fault() {
        sched::fail_current(format_args!("{}", info.message()));
        sched::stop_here()
    }
    fatal(format_args!("{info}"))
}
