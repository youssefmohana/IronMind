//! GPU memory readings and the accounting built on them.

use crate::sched::Capacity;
use anyhow::{bail, Context, Result};
use std::process::Command;

#[derive(Clone, Debug)]
pub struct Reading {
    pub index: u32,
    pub name: String,
    pub total: u64,
    pub used: u64,
}

pub fn read_nvidia_smi() -> Result<Vec<Reading>> {
    let out = Command::new("nvidia-smi")
        .args(["--query-gpu=index,memory.total,memory.used,name", "--format=csv,noheader,nounits"])
        .output()
        .context("could not run nvidia-smi")?;
    if !out.status.success() {
        bail!("nvidia-smi failed: {}", String::from_utf8_lossy(&out.stdout).trim());
    }
    parse(&String::from_utf8_lossy(&out.stdout))
}

fn parse(csv: &str) -> Result<Vec<Reading>> {
    csv.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|line| {
            let mut f = line.splitn(4, ',').map(str::trim);
            let mut next = || f.next().with_context(|| format!("unexpected nvidia-smi line: {line}"));
            Ok(Reading {
                index: next()?.parse()?,
                total: next()?.parse()?,
                used: next()?.parse()?,
                name: next()?.to_string(),
            })
        })
        .collect()
}

#[derive(Clone, Debug)]
pub struct Gpu {
    pub index: u32,
    pub name: String,
    pub total: u64,
    pub used: u64,
    /// Memory used by programs aid did not start, as last seen.
    baseline: u64,
}

impl Gpu {
    pub fn new(r: Reading) -> Self {
        Gpu { index: r.index, name: r.name, total: r.total, used: r.used, baseline: r.used }
    }

    pub fn update(&mut self, used: u64, jobs_running: bool) {
        self.used = used;
        // With jobs running, total use is only an upper bound on outside use.
        self.baseline = if jobs_running { self.baseline.min(used) } else { used };
    }

    /// Outside use. A job using more than it reserved also shows up here, which
    /// keeps admission safe.
    pub fn external(&self, reserved: u64) -> u64 {
        self.baseline.max(self.used.saturating_sub(reserved))
    }

    pub fn capacity(&self, reserved: u64, margin: u64) -> Capacity {
        let usable = self.total.saturating_sub(margin);
        Capacity {
            index: self.index,
            usable,
            available: usable.saturating_sub(reserved).saturating_sub(self.external(reserved)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gpu(used: u64) -> Gpu {
        Gpu::new(Reading { index: 0, name: "test".into(), total: 8000, used })
    }

    #[test]
    fn parses_nvidia_smi_output() {
        let r = parse("0, 4096, 134, GeForce GTX 1650\r\n1, 24576, 0, RTX, odd name\n").unwrap();
        assert_eq!((r[0].total, r[0].used, r[0].name.as_str()), (4096, 134, "GeForce GTX 1650"));
        assert_eq!(r[1].name, "RTX, odd name");
        assert!(parse("garbage").is_err());
    }

    #[test]
    fn reservation_counts_before_the_job_allocates() {
        let g = gpu(500);
        assert_eq!(g.capacity(3000, 200).available, 8000 - 200 - 3000 - 500);
    }

    #[test]
    fn allocated_memory_is_not_counted_twice() {
        let mut g = gpu(500);
        g.update(3500, true);
        assert_eq!(g.capacity(3000, 200).available, 8000 - 200 - 3000 - 500);
    }

    #[test]
    fn overuse_reduces_availability() {
        let mut g = gpu(500);
        g.update(6000, true);
        assert_eq!(g.capacity(3000, 200).available, 8000 - 200 - 6000);
    }

    #[test]
    fn outside_memory_is_released() {
        let mut g = gpu(5000);
        g.update(100, true);
        assert_eq!(g.external(3000), 100);
    }
}
