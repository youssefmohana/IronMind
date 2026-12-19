//! Memory: a kernel heap, and a pool that AI jobs draw their budgets from.
//!
//! Each job gets one arena of the size it asked for, and everything it allocates
//! comes from there. A job cannot use more than its budget, and stopping it
//! returns all of its memory at once, whatever state it was in.
//!
//! Kernel data must never be allocated while a job is the current task, because
//! it would vanish with the job. Shared kernel state is fixed-size for that reason.

use crate::cpu::Global;
use crate::sched::{MAX_JOBS, SESSIONS};
use core::alloc::{GlobalAlloc, Layout};
use core::ptr::{null_mut, NonNull};
use core::sync::atomic::{AtomicUsize, Ordering};
use linked_list_allocator::Heap;
use uefi::mem::memory_map::{MemoryMap, MemoryMapOwned, MemoryType};

const KERNEL_HEAP: usize = 32 << 20;
/// Memory of each shell session, apart from the kernel and the AI jobs.
pub const SESSION_HEAP: usize = 48 << 20;
const PAGE: usize = 4096;

struct Arena {
    heap: Heap,
    start: usize,
    size: usize,
    peak: usize,
}

impl Arena {
    const EMPTY: Arena = Arena { heap: Heap::empty(), start: 0, size: 0, peak: 0 };
}

static KERNEL: Global<Heap> = Global::new(Heap::empty());
static POOL: Global<Heap> = Global::new(Heap::empty());
/// Jobs first, then sessions.
static ARENAS: Global<[Arena; MAX_JOBS + SESSIONS]> = Global::new([Arena::EMPTY; MAX_JOBS + SESSIONS]);
/// Arena of the running job, or `NO_ARENA` while a kernel task runs.
static CURRENT: AtomicUsize = AtomicUsize::new(NO_ARENA);
pub const NO_ARENA: usize = usize::MAX;

struct Allocator;

#[global_allocator]
static ALLOCATOR: Allocator = Allocator;

fn take(heap: &mut Heap, layout: Layout) -> *mut u8 {
    heap.allocate_first_fit(layout).map_or(null_mut(), |p| p.as_ptr())
}

unsafe impl GlobalAlloc for Allocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        match CURRENT.load(Ordering::Relaxed) {
            NO_ARENA => KERNEL.with(|h| take(h, layout)),
            i => ARENAS.with(|a| {
                let arena = &mut a[i];
                let p = take(&mut arena.heap, layout);
                arena.peak = arena.peak.max(arena.heap.used());
                p
            }),
        }
    }
    /// A block goes back to the heap it came from, whichever task frees it: a
    /// kernel call can free memory of the job or shell that made the call.
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        let ptr = NonNull::new_unchecked(p);
        let at = p as usize;
        let in_arena = ARENAS.with(|a| {
            let Some(arena) = a.iter_mut().find(|r| r.size > 0 && (r.start..r.start + r.size).contains(&at)) else {
                return false;
            };
            arena.heap.deallocate(ptr, layout);
            true
        });
        if !in_arena {
            KERNEL.with(|h| {
                // Memory of a job that has ended is back in the pool already.
                if (h.bottom() as usize..h.top() as usize).contains(&at) {
                    h.deallocate(ptr, layout);
                }
            });
        }
    }
}

pub fn set_current(arena: usize) {
    CURRENT.store(arena, Ordering::Relaxed);
}

/// Take over the largest block of free memory. The firmware's own page tables
/// and descriptor tables stay in use, so its memory is left alone.
/// `graphics` is extra kernel memory for the desktop.
pub fn init(map: &MemoryMapOwned, graphics: usize) {
    let kernel = KERNEL_HEAP + graphics.next_multiple_of(PAGE);
    let best = map
        .entries()
        .filter(|d| d.ty == MemoryType::CONVENTIONAL && d.phys_start >= 1 << 20)
        .max_by_key(|d| d.page_count)
        .expect("no free memory");
    let (start, size) = (best.phys_start as usize, best.page_count as usize * PAGE);
    let sessions = SESSIONS * SESSION_HEAP;
    assert!(size >= kernel + sessions + KERNEL_HEAP, "not enough memory for IronMind");
    unsafe {
        KERNEL.with(|h| h.init(start as *mut u8, kernel));
        POOL.with(|h| h.init((start + kernel + sessions) as *mut u8, size - kernel - sessions));
    }
    ARENAS.with(|a| {
        for n in 0..SESSIONS {
            a[MAX_JOBS + n] = Arena { start: start + kernel + n * SESSION_HEAP, size: SESSION_HEAP, ..Arena::EMPTY };
        }
    });
    for n in 0..SESSIONS {
        reset_arena(MAX_JOBS + n);
    }
}

/// Empty a session's memory, for a new start.
pub fn reset_arena(i: usize) {
    ARENAS.with(|a| {
        let (start, size) = (a[i].start, a[i].size);
        a[i] = Arena { start, size, ..Arena::EMPTY };
        unsafe { a[i].heap.init(start as *mut u8, size) };
    });
}

fn arena_layout(size: usize) -> Option<Layout> {
    Layout::from_size_align(size.checked_next_multiple_of(PAGE)?, PAGE).ok()
}

/// Give arena `i` its budget. Returns false if the pool has no block that large.
pub fn open_arena(i: usize, size: usize) -> bool {
    let Some(layout) = arena_layout(size) else { return false };
    let p = POOL.with(|h| take(h, layout));
    if p.is_null() {
        return false;
    }
    ARENAS.with(|a| {
        a[i] = Arena { start: p as usize, size: layout.size(), ..Arena::EMPTY };
        unsafe { a[i].heap.init(p, layout.size()) };
    });
    true
}

/// Return an arena to the pool. The job must no longer be running.
pub fn close_arena(i: usize) {
    let (start, size) = ARENAS.with(|a| {
        let old = core::mem::replace(&mut a[i], Arena::EMPTY);
        (old.start, old.size)
    });
    if let (Some(p), Some(layout)) = (NonNull::new(start as *mut u8), arena_layout(size)) {
        POOL.with(|h| unsafe { h.deallocate(p, layout) });
    }
}

pub fn arena_peak(i: usize) -> usize {
    ARENAS.with(|a| a[i].peak)
}

pub struct Usage {
    pub used: usize,
    pub size: usize,
}

pub fn kernel_usage() -> Usage {
    KERNEL.with(|h| Usage { used: h.used(), size: h.size() })
}
pub fn pool_usage() -> Usage {
    POOL.with(|h| Usage { used: h.used(), size: h.size() })
}
