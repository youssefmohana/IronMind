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
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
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
    /// Nothing at or after this address was ever written through the heap.
    high: usize,
}

impl Arena {
    const EMPTY: Arena = Arena { heap: Heap::empty(), start: 0, size: 0, peak: 0, high: 0 };
}

static KERNEL: Global<Heap> = Global::new(Heap::empty());
/// Memory is cleared in pieces of this size, each in a few microseconds.
const PIECE: usize = 256 << 10;
/// How much of the memory that no job has used yet idle cores clear after the
/// start. A node leaves it alone: in a virtual machine, clearing takes it from the host.
const WARM: usize = if cfg!(feature = "desktop") { 1 << 30 } else { 0 };

/// The memory for jobs. What is free is written down here, not in the free memory
/// itself, so that a piece that was cleared stays clear.
struct Pool {
    /// (start, size), by address, with no two that touch. Never more than one
    /// between any two arenas, so it never grows past what `init` reserves.
    free: Vec<(usize, usize)>,
    size: usize,
    largest: usize,
    base: usize,
    /// A bit for each piece from `base` on: all of its bytes are zero, except
    /// those in an arena that was opened since.
    clean: Vec<u64>,
    /// Pieces that idle cores should still clear, and where they look next.
    wanted: usize,
    next: usize,
}

impl Pool {
    const EMPTY: Pool = Pool { free: Vec::new(), size: 0, largest: 0, base: 0, clean: Vec::new(), wanted: 0, next: 0 };

    /// Take from the smallest block that fits, so that the large ones stay whole.
    fn take(&mut self, size: usize) -> Option<usize> {
        let i = (0..self.free.len()).filter(|&i| self.free[i].1 >= size).min_by_key(|&i| self.free[i].1)?;
        let (start, len) = self.free[i];
        if len == size {
            self.free.remove(i);
        } else {
            self.free[i] = (start + size, len - size);
        }
        Some(start)
    }

    fn give(&mut self, start: usize, size: usize) {
        let i = self.free.partition_point(|b| b.0 < start);
        let joins_next = self.free.get(i).is_some_and(|b| start + size == b.0);
        let joins_last = i > 0 && self.free[i - 1].0 + self.free[i - 1].1 == start;
        match (joins_last, joins_next) {
            (true, true) => self.free[i - 1].1 += size + self.free.remove(i).1,
            (true, false) => self.free[i - 1].1 += size,
            (false, true) => self.free[i] = (start, size + self.free[i].1),
            (false, false) => self.free.insert(i, (start, size)),
        }
        for n in (start - self.base) / PIECE..(start + size - self.base).div_ceil(PIECE) {
            self.clean[n / 64] &= !(1 << (n % 64));
        }
        self.wanted += size / PIECE;
        self.next = self.next.min(start);
    }

    fn is_clean(&self, at: usize) -> bool {
        let n = (at - self.base) / PIECE;
        self.clean[n / 64] >> (n % 64) & 1 == 1
    }

    /// Clear the next piece that is free as a whole and not clean. The lock keeps
    /// it from being handed out meanwhile.
    fn clear_one(&mut self) -> bool {
        if self.wanted == 0 {
            return false;
        }
        for i in 0..self.free.len() {
            let (start, size) = self.free[i];
            let mut at = self.base + (start.max(self.next) - self.base).next_multiple_of(PIECE);
            while at + PIECE <= start + size {
                if !self.is_clean(at) {
                    // SAFETY: free memory of the pool, which nobody else has while the lock is held.
                    unsafe { (at as *mut u8).write_bytes(0, PIECE) };
                    let n = (at - self.base) / PIECE;
                    self.clean[n / 64] |= 1 << (n % 64);
                    self.wanted -= 1;
                    self.next = at + PIECE;
                    return true;
                }
                at += PIECE;
            }
        }
        self.wanted = 0;
        false
    }
}

static POOL: Global<Pool> = Global::new(Pool::EMPTY);
/// Set while there may be something to clear, so that idle cores need no lock to know.
static TO_CLEAR: AtomicBool = AtomicBool::new(false);
/// Jobs first, then sessions.
static ARENAS: Global<Vec<Arena>> = Global::new(Vec::new());
/// Arena of the job running on each core, or `NO_ARENA` while a kernel task runs.
static CURRENT: [AtomicUsize; MAX_CORES] = [const { AtomicUsize::new(NO_ARENA) }; MAX_CORES];
pub const NO_ARENA: usize = usize::MAX;

/// Room for the heap's note at the start of free memory.
const NOTE: usize = 16;

/// Blocks that the kernel kept longer than the job they belonged to: a bug, see `dealloc`.
static KEPT_TOO_LONG: AtomicUsize = AtomicUsize::new(0);

/// How many since this was last asked.
pub fn kept_too_long() -> usize {
    KEPT_TOO_LONG.swap(0, Ordering::Relaxed)
}

struct Allocator;

#[global_allocator]
static ALLOCATOR: Allocator = Allocator;

fn take(heap: &mut Heap, layout: Layout) -> *mut u8 {
    heap.allocate_first_fit(layout).map_or(null_mut(), |p| p.as_ptr())
}

// SAFETY: both heaps are only used behind their locks, and give out memory that no one else has. A
// block goes back to the heap whose range it lies in.
unsafe impl GlobalAlloc for Allocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // The arena and the allocation in one step: the task may move to another core.
        cpu::without_irqs(|| match current() {
            NO_ARENA => KERNEL.with(|h| take(h, layout)),
            i => ARENAS.with(|a| {
                let arena = &mut a[i];
                let p = take(&mut arena.heap, layout);
                arena.peak = arena.peak.max(arena.heap.used());
                if !p.is_null() {
                    // The heap keeps a note of two words in the free memory that follows.
                    arena.high = arena.high.max((p as usize + layout.size()).next_multiple_of(NOTE) + NOTE);
                }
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
                if (h.bottom() as usize..h.top() as usize).contains(&at) {
                    h.deallocate(ptr, layout);
                } else {
                    // It was a job's that has ended, and is in the pool already. The kernel
                    // should not have kept it: another job can have it by now.
                    KEPT_TOO_LONG.fetch_add(1, Ordering::Relaxed);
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
    // SAFETY: the firmware's list says that this memory is free, and nothing else has been given
    // it.
    unsafe {
        KERNEL.with(|h| h.init(start as *mut u8, kernel));
    }
    let pool: usize = blocks.iter().filter(|b| b.1 >= MIN_POOL).map(|b| b.1).sum();
    let jobs = (pool / JOB_SHARE).clamp(MIN_JOBS, MOST_JOBS);
    MAX_JOBS.store(jobs, Ordering::Relaxed);
    let used = || blocks.iter().filter(|b| b.1 >= MIN_POOL);
    let base = used().map(|b| b.0).min().unwrap_or(0) & !(PIECE - 1);
    let end = used().map(|b| b.0 + b.1).max().unwrap_or(0);
    let mut p = Pool { base, next: base, clean: alloc::vec![0; (end - base).div_ceil(PIECE * 64)], ..Pool::EMPTY };
    p.free.reserve_exact(jobs + MAX_POOLS + 1);
    for &(at, len) in used() {
        p.give(at, len);
    }
    p.size = pool;
    p.largest = p.free.iter().map(|b| b.1).max().unwrap_or(0);
    p.wanted = pool.min(WARM) / PIECE;
    POOL.with(|old| *old = p);
    TO_CLEAR.store(WARM > 0, Ordering::Relaxed);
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
        // SAFETY: the session has ended, or not begun: no one uses its memory, which stays this
        // arena's.
        unsafe { a[i].heap.init(start as *mut u8, size) };
    });
}

/// Give arena `i` its budget. Returns false if the pool has no block that large.
pub fn open_arena(i: usize, size: usize) -> bool {
    let Some(size) = size.checked_next_multiple_of(PAGE) else { return false };
    let Some(start) = POOL.with(|p| p.take(size)) else { return false };
    ARENAS.with(|a| {
        a[i] = Arena { start, size, high: start + NOTE, ..Arena::EMPTY };
        // SAFETY: the pool gave these bytes to this arena alone, until `close_arena`.
        unsafe { a[i].heap.init(start as *mut u8, size) };
    });
    true
}

/// Return an arena to the pool. The job must no longer be running.
pub fn close_arena(i: usize) {
    let (start, size) = ARENAS.with(|a| {
        let old = core::mem::replace(&mut a[i], Arena::EMPTY);
        (old.start, old.size)
    });
    if size > 0 {
        POOL.with(|p| p.give(start, size));
        TO_CLEAR.store(true, Ordering::Relaxed);
    }
}

/// For a core with nothing to do: clear a piece of free memory, so that the next
/// job starts sooner. False if there is none.
pub fn clear_one() -> bool {
    if !TO_CLEAR.load(Ordering::Relaxed) {
        return false;
    }
    let more = POOL.with(|p| p.clear_one());
    if !more {
        TO_CLEAR.store(false, Ordering::Relaxed);
        // An arena may have come back in between.
        if POOL.with(|p| p.wanted > 0) {
            TO_CLEAR.store(true, Ordering::Relaxed);
        }
    }
    more
}

/// Memory of the running job up to here may have been written by the kernel.
pub fn current_high() -> usize {
    cpu::without_irqs(|| match current() {
        NO_ARENA => usize::MAX,
        i => ARENAS.with(|a| a[i].high),
    })
}

/// Clear `region` of the running job's arena, on all cores, except for what is clear
/// already. `high` is `current_high` from before the region was allocated.
pub fn clear(region: &mut [u8], high: usize) {
    // Same start for every piece as in the pool, so that each lies in one of its pieces.
    let start = region.as_ptr() as usize;
    let head = (start.next_multiple_of(PIECE) - start).min(region.len());
    let (first, rest) = region.split_at_mut(head);
    first.fill(0);
    ai::parallel::for_pieces(rest, PIECE, |_, piece| {
        let at = piece.as_ptr() as usize;
        if at < high || !POOL.with(|p| p.is_clean(at)) {
            piece.fill(0);
        }
    });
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
/// What programs may make the kernel take for them, such as names of files. The rest
/// is for the kernel: when that runs out, everything stops.
pub fn kernel_spare() -> usize {
    let Usage { used, size } = kernel_usage();
    (size - used).saturating_sub(size / 16)
}
/// All blocks together.
pub fn pool_usage() -> Usage {
    POOL.with(|p| Usage { used: p.size - p.free.iter().map(|b| b.1).sum::<usize>(), size: p.size })
}
/// The largest budget one job can ever get: the size of the largest pool block.
pub fn pool_largest() -> usize {
    POOL.with(|p| p.largest)
}
