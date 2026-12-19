//! Job admission policy: which waiting jobs may start, given free memory.
//!
//! Jobs are taken by priority, then by submission order. The first job that does
//! not fit blocks everything after it, so a stream of small jobs cannot starve a
//! large one.

use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Priority {
    Low,
    Normal,
    High,
}

impl Priority {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "low" => Some(Self::Low),
            "normal" => Some(Self::Normal),
            "high" => Some(Self::High),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Normal => "normal",
            Self::High => "high",
        }
    }
    /// Timer ticks a job may run before the next one gets the CPU.
    pub fn quantum(self) -> u32 {
        match self {
            Self::Low => 1,
            Self::Normal => 2,
            Self::High => 6,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Waiting {
    pub id: u32,
    pub priority: Priority,
    pub mem: usize,
}

/// Ids of the jobs to start now, in order.
pub fn admit(waiting: &[Waiting], mut free: usize, mut slots: usize) -> Vec<u32> {
    let mut order = waiting.to_vec();
    order.sort_by(|a, b| b.priority.cmp(&a.priority).then(a.id.cmp(&b.id)));
    let mut out = Vec::new();
    for job in order {
        if slots == 0 || job.mem > free {
            break;
        }
        free -= job.mem;
        slots -= 1;
        out.push(job.id);
    }
    out
}

/// Parse "64M", "512K" or "1G" into bytes.
pub fn parse_size(s: &str) -> Option<usize> {
    let shift = match s.as_bytes().last()?.to_ascii_lowercase() {
        b'k' => 10,
        b'm' => 20,
        b'g' => 30,
        _ => return None,
    };
    let n: usize = s[..s.len() - 1].parse().ok()?;
    let bytes = n.checked_mul(1 << shift)?;
    (bytes > 0).then_some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Priority::*;

    fn job(id: u32, priority: Priority, mem: usize) -> Waiting {
        Waiting { id, priority, mem }
    }

    #[test]
    fn never_overcommits() {
        let jobs = [job(1, Normal, 40), job(2, Normal, 40), job(3, Normal, 40)];
        assert_eq!(admit(&jobs, 100, 8), [1, 2]);
    }
    #[test]
    fn priority_beats_order() {
        assert_eq!(admit(&[job(1, Low, 60), job(2, High, 60)], 100, 8), [2]);
    }
    #[test]
    fn small_jobs_cannot_starve_a_large_one() {
        assert!(admit(&[job(1, Normal, 200), job(2, Normal, 1)], 100, 8).is_empty());
    }
    #[test]
    fn respects_slots() {
        assert_eq!(admit(&[job(1, Low, 1), job(2, Low, 1)], 100, 1), [1]);
    }
    #[test]
    fn sizes() {
        assert_eq!(parse_size("64M"), Some(64 << 20));
        assert_eq!(parse_size("1g"), Some(1 << 30));
        for bad in ["", "M", "64", "0M", "-1M", "99999999999999999G", "é"] {
            assert_eq!(parse_size(bad), None, "{bad}");
        }
    }
}
