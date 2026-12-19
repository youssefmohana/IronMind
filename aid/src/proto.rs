//! Wire format: one JSON request line per connection, then JSON reply lines.
//! A `Reply::Data { len }` line is followed by `len` raw bytes of job output.
//!
//! The daemon runs commands, so every request carries a random token that only
//! the current user can read. Without it, any local user, or a web page posting
//! to localhost, could run programs.

use crate::sched::Priority;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize)]
pub struct Envelope {
    pub token: String,
    pub request: Request,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum Request {
    Ping,
    Run(RunSpec),
    Ps,
    Gpus,
    Logs { id: u64, follow: bool },
    Stop { id: u64 },
    Shutdown,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct RunSpec {
    pub command: Vec<String>,
    pub cwd: PathBuf,
    pub env: BTreeMap<String, String>,
    /// MiB. Zero means a CPU job.
    pub vram: u64,
    pub priority: Priority,
    /// Attached jobs stop when their client disconnects.
    pub detach: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JobState {
    Queued,
    Running,
    Done,
    Failed,
    Stopped,
}

impl JobState {
    pub fn finished(self) -> bool {
        !matches!(self, JobState::Queued | JobState::Running)
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct JobInfo {
    pub id: u64,
    pub state: JobState,
    pub priority: Priority,
    pub vram: u64,
    pub gpu: Option<u32>,
    pub exit_code: Option<i32>,
    /// Time waiting for queued jobs, otherwise time running.
    pub seconds: u64,
    pub command: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct GpuInfo {
    pub index: u32,
    pub name: String,
    pub total: u64,
    pub used: u64,
    pub reserved: u64,
    pub available: u64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Reply {
    Ok,
    Error { message: String },
    Submitted { id: u64 },
    Jobs { jobs: Vec<JobInfo> },
    Gpus { gpus: Vec<GpuInfo> },
    Data { len: usize },
    Finished { state: JobState, exit_code: i32, error: Option<String> },
}

pub fn send<T: Serialize>(w: &mut impl Write, msg: &T) -> Result<()> {
    let mut line = serde_json::to_vec(msg)?;
    line.push(b'\n');
    w.write_all(&line)?;
    Ok(())
}

pub fn recv<T: for<'a> Deserialize<'a>>(r: &mut impl BufRead) -> Result<T> {
    let mut line = String::new();
    if r.read_line(&mut line)? == 0 {
        anyhow::bail!("connection closed");
    }
    Ok(serde_json::from_str(&line)?)
}

/// Where the daemon listens. Stored in the state folder.
#[derive(Serialize, Deserialize)]
pub struct Endpoint {
    pub port: u16,
    pub token: String,
}

pub fn home() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("AID_HOME") {
        return Ok(dir.into());
    }
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    Ok(PathBuf::from(std::env::var_os(var).with_context(|| format!("{var} is not set"))?).join(".aid"))
}

impl Endpoint {
    pub fn path(home: &Path) -> PathBuf {
        home.join("endpoint.json")
    }

    pub fn load(home: &Path) -> Result<Self> {
        Ok(serde_json::from_slice(&std::fs::read(Self::path(home))?)?)
    }

    pub fn save(&self, home: &Path) -> Result<()> {
        let path = Self::path(home);
        let _ = std::fs::remove_file(&path);
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
        opts.open(&path)?.write_all(&serde_json::to_vec(self)?)?;
        Ok(())
    }
}
