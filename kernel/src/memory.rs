//! Memory: a kernel heap, and a pool that AI jobs draw their budgets from.
//!
//! Each job gets one arena of the size it asked for, and everything it allocates
//! comes from there. A job cannot use more than its budget, and stopping it
//! returns all of its memory at once, whatever state it was in.
//!
//! Kernel data must never be allocated while a job is the current task, because
//! it would vanish with the job. Shared kernel state is sized once at boot, from the kernel heap, for that reason.

use crate::cpu::{self, Global, MAX_CORES};
use crate::sched::SESSIONS;
use alloc::vec::Vec;
use core::alloc::{GlobalAlloc, Layout};
use core::ptr::{null_mut, NonNull};
use core::sync::atomic::{AtomicUsize, Ordering};
use linked_list_allocator::Heap;
use uefi::mem::memory_map::{MemoryMap, MemoryMapOwned, MemoryType};

const PAGE: usize = 4096;
const MB: usize = 1 << 20;
/// The AI pool takes up to this many separate blocks of free memory.
/// shortcut: blocks past the 8 largest stay unused, raise it if a PC's map is that broken up.
const MAX_POOLS: usize = 8;
/// Blocks smaller than this are not worth a pool of their own.
const MIN_POOL: usize = if cfg!(feature = "desktop") { 16 * MB } else { 4 * MB };
/// Memory of each shell session, apart from the kernel and the AI jobs. Set at boot.
static SESSION_HEAP: AtomicUsize = AtomicUsize::new(0);
/// Jobs that may run at once: one per 32 MB of the AI pool. Set at boot.
static MAX_JOBS: AtomicUsize = AtomicUsize::new(0);
const JOB_SHARE: usize = 32 * MB;
/// A node, IronMind without the desktop, makes do with less.
const LEAST_KERNEL: usize = if cfg!(feature = "desktop") { 32 * MB } else { 8 * MB };
const LEAST_SESSION: usize = if cfg!(feature = "desktop") { 48 * MB } else { 6 * MB };
const MIN_JOBS: usize = 8;
/// The scheduler wakes waiting tasks through a 64-bit mask, see `sched::Mutex`.
pub const MOST_JOBS: usize = 56;

pub fn max_jobs() -> usize {
    MAX_JOBS.load(Ordering::Relaxed)
}

/// Kernel heap and shell memory grow with the PC: a fixed share of all its
/// memory, never under the minimum IronMind needs, never wastefully large.
fn share(total: usize, part: usize, min: usize, max: usize) -> usize {
    (total / part).clamp(min, max) & !(PAGE - 1)
}

/// Memory of each shell session.
pub fn session_size() -> usize {
    SESSION_HEAP.load(Ordering::Relaxed)
}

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
const NO_HEAP: Heap = Heap::empty();
/// Largest block first.
static POOLS: Global<[Heap; MAX_POOLS]> = Global::new([NO_HEAP; MAX_POOLS]);
/// Jobs first, then sessions.
static ARENAS: Global<Vec<Arena>> = Global::new(Vec::new());
/// Arena of the job running on each core, or `NO_ARENA` while a kernel task runs.
static CURRENT: [AtomicUsize; MAX_CORES] = [const { AtomicUsize::new(NO_ARENA) }; MAX_CORES];
pub const NO_ARENA: usize = usize::MAX;

struct Allocator;

#[global_allocator]
static ALLOCATOR: Allocator = Allocator;

fn take(heap: &mut Heap, layout: Layout) -> *mut u8 {
    heap.allocate_first_fit(layout).map_or(null_mut(), |p| p.as_ptr())
}

unsafe impl GlobalAlloc for Allocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // The arena and the allocation in one step: the task may move to another core.
        cpu::without_irqs(|| match current() {
            NO_ARENA => KERNEL.with(|h| take(h, layout)),
            i => ARENAS.with(|a| {
                let arena = &mut a[i];
                let p = take(&mut arena.heap, layout);
                arena.peak = arena.peak.max(arena.heap.used());
                p
            }),
        })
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

/// The arena of this core. Call with interrupts off.
fn current() -> usize {
    CURRENT[cpu::core()].load(Ordering::Relaxed)
}

/// The arena this core allocates from now, or `NO_ARENA` for the kernel heap.
pub fn current_arena() -> usize {
    cpu::without_irqs(current)
}

pub fn set_current(arena: usize) {
    cpu::without_irqs(|| CURRENT[cpu::core()].store(arena, Ordering::Relaxed));
}

/// Take over the PC's free memory, however much it has and however it is split.
/// The kernel and the shells go at the start of the largest block; the rest of it
/// and the other large blocks become the AI pool. The firmware's own page tables
/// and descriptor tables stay in use, so its memory is left alone.
/// `graphics` is extra kernel memory for the desktop.
pub fn init(map: &MemoryMapOwned, graphics: usize) {
    let mut blocks = [(0usize, 0usize); MAX_POOLS];
    let mut total = 0;
    for d in map.entries().filter(|d| d.ty == MemoryType::CONVENTIONAL && d.phys_start >= 1 << 20) {
        let block = (d.phys_start as usize, d.page_count as usize * PAGE);
        total += block.1;
        // Keep the largest blocks, largest first.
        if let Some(i) = blocks.iter().position(|b| block.1 > b.1) {
            blocks.copy_within(i..MAX_POOLS - 1, i + 1);
            blocks[i] = block;
        }
    }
    let kernel = share(total, 64, LEAST_KERNEL, 256 * MB) + graphics.next_multiple_of(PAGE);
    let session = share(total, 32, LEAST_SESSION, 512 * MB);
    SESSION_HEAP.store(session, Ordering::Relaxed);
    let (start, size) = blocks[0];
    let own = kernel + SESSIONS * session;
    assert!(size >= own + MIN_POOL, "not enough memory for IronMind: {} MB free in one block, needs {} MB", size / MB, (own + MIN_POOL) / MB);
    blocks[0] = (start + own, size - own);
    unsafe {
        KERNEL.with(|h| h.init(start as *mut u8, kernel));
        POOLS.with(|pools| {
            for (heap, &(at, len)) in pools.iter_mut().zip(&blocks) {
                if len >= MIN_POOL {
                    heap.init(at as *mut u8, len);
                }
            }
        });
    }
    let pool: usize = blocks.iter().filter(|b| b.1 >= MIN_POOL).map(|b| b.1).sum();
    let jobs = (pool / JOB_SHARE).clamp(MIN_JOBS, MOST_JOBS);
    MAX_JOBS.store(jobs, Ordering::Relaxed);
    // Built outside the lock: allocating takes the kernel heap, never an arena, here.
    let mut arenas: Vec<Arena> = (0..jobs + SESSIONS).map(|_| Arena::EMPTY).collect();
    for n in 0..SESSIONS {
        arenas[jobs + n] = Arena { start: start + kernel + n * session, size: session, ..Arena::EMPTY };
    }
    ARENAS.with(|a| *a = arenas);
    for n in 0..SESSIONS {
        reset_arena(jobs + n);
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
    let p = POOLS.with(|pools| {
        pools.iter_mut().filter(|h| h.size() > 0).map(|h| take(h, layout)).find(|p| !p.is_null()).unwrap_or(null_mut())
    });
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
        POOLS.with(|pools| {
            if let Some(h) = pools.iter_mut().find(|h| (h.bottom() as usize..h.top() as usize).contains(&start)) {
                unsafe { h.deallocate(p, layout) };
            }
        });
    }
}

/// Bytes still free in the running job's arena, 0 for kernel tasks.
pub fn current_free() -> usize {
    cpu::without_irqs(|| match current() {
        NO_ARENA => 0,
        i => ARENAS.with(|a| a[i].heap.free()),
    })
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
/// All pool blocks together.
pub fn pool_usage() -> Usage {
    POOLS.with(|pools| Usage { used: pools.iter().map(|h| h.used()).sum(), size: pools.iter().map(|h| h.size()).sum() })
}
/// The largest budget one job can ever get: the size of the largest pool block.
pub fn pool_largest() -> usize {
    POOLS.with(|pools| pools.iter().map(|h| h.size()).max().unwrap_or(0))
}
