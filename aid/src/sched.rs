//! Scheduling policy. Pure functions only, so it can be tested without a GPU.
//!
//! Waiting jobs are considered by priority, then by submission order. When a job
//! does not fit, it holds the GPU it is most likely to get, and later jobs cannot
//! use that GPU. A stream of small jobs therefore cannot starve a large one.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Priority {
    Low,
    Normal,
    High,
}

#[derive(Clone, Debug)]
pub struct Waiting {
    pub id: u64,
    pub priority: Priority,
    /// MiB. Zero means a CPU job.
    pub vram: u64,
}

/// Capacity of one GPU, in MiB.
#[derive(Clone, Debug)]
pub struct Capacity {
    pub index: u32,
    /// The most any job could ever get on this GPU.
    pub usable: u64,
    pub available: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    pub id: u64,
    /// `None` for CPU jobs.
    pub gpu: Option<u32>,
}

/// Decide which waiting jobs start now, and where.
pub fn place(waiting: &[Waiting], gpus: &[Capacity]) -> Vec<Placement> {
    let mut order: Vec<&Waiting> = waiting.iter().collect();
    order.sort_by(|a, b| b.priority.cmp(&a.priority).then(a.id.cmp(&b.id)));

    let mut gpus = gpus.to_vec();
    let mut held = vec![false; gpus.len()];
    let mut out = Vec::new();

    for job in order {
        if job.vram == 0 {
            out.push(Placement { id: job.id, gpu: None });
            continue;
        }
        // Best fit: leave the larger gaps for larger jobs.
        let fit = (0..gpus.len())
            .filter(|&i| !held[i] && gpus[i].available >= job.vram)
            .min_by_key(|&i| gpus[i].available);
        if let Some(i) = fit {
            gpus[i].available -= job.vram;
            out.push(Placement { id: job.id, gpu: Some(gpus[i].index) });
            continue;
        }
        let hold = (0..gpus.len())
            .filter(|&i| !held[i] && gpus[i].usable >= job.vram)
            .max_by_key(|&i| gpus[i].available);
        if let Some(i) = hold {
            held[i] = true;
        }
    }
    out
}

/// Parse "6G", "1.5GB", "512M" or "512" (MiB) into MiB.
pub fn parse_vram(s: &str) -> Result<u64, String> {
    let t = s.trim().to_ascii_lowercase();
    let split = t.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(t.len());
    let (number, unit) = t.split_at(split);
    let scale = match unit.trim() {
        "" | "m" | "mb" | "mib" => 1.0,
        "g" | "gb" | "gib" => 1024.0,
        other => return Err(format!("unknown unit '{other}', use M or G")),
    };
    let n: f64 = number.parse().map_err(|_| format!("'{s}' is not a size like 6G or 512M"))?;
    let mib = (n * scale).ceil();
    if mib < 1.0 {
        return Err("size must be at least 1M (use --cpu for jobs without a GPU)".into());
    }
    if mib > 1e9 {
        return Err(format!("'{s}' is too large"));
    }
    Ok(mib as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Priority::*;

    fn job(id: u64, priority: Priority, vram: u64) -> Waiting {
        Waiting { id, priority, vram }
    }
    fn gpu(index: u32, usable: u64, available: u64) -> Capacity {
        Capacity { index, usable, available }
    }
    fn started(jobs: &[Waiting], gpus: &[Capacity]) -> Vec<(u64, Option<u32>)> {
        place(jobs, gpus).into_iter().map(|p| (p.id, p.gpu)).collect()
    }

    #[test]
    fn never_overcommits() {
        let jobs = [job(1, Normal, 3000), job(2, Normal, 3000), job(3, Normal, 3000)];
        assert_eq!(started(&jobs, &[gpu(0, 8000, 8000)]), [(1, Some(0)), (2, Some(0))]);
    }

    #[test]
    fn priority_beats_submission_order() {
        let jobs = [job(1, Low, 5000), job(2, Normal, 5000), job(3, High, 5000)];
        assert_eq!(started(&jobs, &[gpu(0, 8000, 8000)]), [(3, Some(0))]);
    }

    #[test]
    fn small_jobs_cannot_starve_a_blocked_large_job() {
        let jobs = [job(1, Normal, 6000), job(2, Normal, 500)];
        assert_eq!(started(&jobs, &[gpu(0, 8000, 4000)]), []);
    }

    #[test]
    fn blocked_job_holds_only_one_gpu() {
        let jobs = [job(1, Normal, 6000), job(2, Normal, 500)];
        let gpus = [gpu(0, 8000, 4000), gpu(1, 8000, 1000)];
        assert_eq!(started(&jobs, &gpus), [(2, Some(1))]);
    }

    #[test]
    fn cpu_jobs_are_never_blocked() {
        let jobs = [job(1, High, 6000), job(2, Low, 0)];
        assert_eq!(started(&jobs, &[gpu(0, 8000, 0)]), [(2, None)]);
    }

    #[test]
    fn picks_tightest_fit() {
        let gpus = [gpu(0, 24000, 24000), gpu(1, 8000, 8000)];
        assert_eq!(started(&[job(1, Normal, 4000)], &gpus), [(1, Some(1))]);
    }

    #[test]
    fn parses_sizes() {
        assert_eq!(parse_vram("6G"), Ok(6144));
        assert_eq!(parse_vram("1.5gb"), Ok(1536));
        assert_eq!(parse_vram("512M"), Ok(512));
        assert_eq!(parse_vram("700"), Ok(700));
        for bad in ["", "G", "6T", "-1G", "0", "1.2.3G"] {
            assert!(parse_vram(bad).is_err(), "{bad} should be rejected");
        }
    }
}
