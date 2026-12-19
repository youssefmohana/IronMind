//! Helper threads that wait busily for work, like the helper cores in IronMind
//! (kernel/src/smp.rs), so that both share work the same way.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::SeqCst};
static OPEN: AtomicU64 = AtomicU64::new(0);
static COUNT: AtomicU64 = AtomicU64::new(0);
static NEXT: AtomicUsize = AtomicUsize::new(0);
static PARTS: AtomicUsize = AtomicUsize::new(0);
static ACTIVE: AtomicUsize = AtomicUsize::new(0);
static WORK: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];
type Work<'a> = &'a (dyn Fn(usize) + Sync);

pub fn start(helpers: usize) {
    for _ in 0..helpers {
        std::thread::spawn(helper);
    }
    if helpers > 0 {
        crate::parallel::set_runner(run);
    }
}

fn run(parts: usize, work: Work, beside: &mut dyn FnMut()) {
    // SAFETY: helpers use the reference only while OPEN holds this number,
    // and this function waits for them before it returns.
    let raw: [usize; 2] = unsafe { std::mem::transmute(work) };
    WORK[0].store(raw[0], SeqCst);
    WORK[1].store(raw[1], SeqCst);
    PARTS.store(parts, SeqCst);
    NEXT.store(0, SeqCst);
    let open = COUNT.fetch_add(1, SeqCst) + 1;
    OPEN.store(open, SeqCst);
    beside();
    take(work, parts, open);
    OPEN.store(0, SeqCst);
    while ACTIVE.load(SeqCst) > 0 {
        std::hint::spin_loop();
    }
}

fn take(work: Work, parts: usize, open: u64) {
    while OPEN.load(SeqCst) == open {
        let i = NEXT.fetch_add(1, SeqCst);
        if i >= parts {
            break;
        }
        work(i);
    }
}

fn helper() {
    let mut done = 0;
    loop {
        let open = OPEN.load(SeqCst);
        if open == 0 || open == done {
            std::hint::spin_loop();
            continue;
        }
        ACTIVE.fetch_add(1, SeqCst);
        if OPEN.load(SeqCst) == open {
            let raw = [WORK[0].load(SeqCst), WORK[1].load(SeqCst)];
            // SAFETY: the work is open and this helper is counted in ACTIVE.
            let work: Work = unsafe { std::mem::transmute(raw) };
            take(work, PARTS.load(SeqCst), open);
            done = open;
        }
        ACTIVE.fetch_sub(1, SeqCst);
    }
}
