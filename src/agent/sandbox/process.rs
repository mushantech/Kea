//! Own a sandbox process group until it has exited. Dropping a pending
//! async tool (including Ctrl+C) reaps it before releasing the project lock.
use crate::error::Result;
use rustix::process::{Pid, Signal, kill_process_group};
use std::{
    process::{Child, ExitStatus},
    time::{Duration, Instant},
};

const TICK: Duration = Duration::from_millis(20);
pub(super) struct Process {
    child: Child,
    #[cfg(target_os = "linux")]
    unit: String,
    started: Instant,
    timeout: Duration,
    closed: bool,
}
pub(super) struct Exit {
    pub status: ExitStatus,
    pub timed_out: bool,
    pub over_quota: bool,
}
impl Process {
    pub fn new(child: Child, _unit: String, timeout: Duration) -> Self {
        Self {
            child,
            #[cfg(target_os = "linux")]
            unit: _unit,
            started: Instant::now(),
            timeout,
            closed: false,
        }
    }
    fn close(&mut self, status: Option<ExitStatus>) -> std::io::Result<ExitStatus> {
        let _ = kill_process_group(Pid::from_child(&self.child), Signal::KILL);
        let status = if let Some(exit) = status {
            exit
        } else {
            #[cfg(target_os = "linux")]
            if !self.unit.is_empty() {
                super::linux::stop(&self.unit);
            }
            self.child.wait()?
        };
        self.closed = true;
        Ok(status)
    }
    fn poll(&mut self, over_quota: impl Fn() -> bool) -> Result<Option<Exit>> {
        let status = self.child.try_wait()?;
        let timed_out = status.is_none() && self.started.elapsed() >= self.timeout;
        let over_quota = over_quota();
        if status.is_none() && !timed_out && !over_quota {
            return Ok(None);
        }
        Ok(Some(Exit {
            status: self.close(status)?,
            timed_out,
            over_quota,
        }))
    }
    pub fn wait(mut self, over_quota: impl Fn() -> bool) -> Result<Exit> {
        loop {
            if let Some(exit) = self.poll(&over_quota)? {
                return Ok(exit);
            }
            std::thread::sleep(TICK)
        }
    }
    pub async fn wait_async(mut self, over_quota: impl Fn() -> bool) -> Result<Exit> {
        loop {
            if let Some(exit) = self.poll(&over_quota)? {
                return Ok(exit);
            }
            tokio::time::sleep(TICK).await;
        }
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        if !self.closed {
            let _ = self.close(None);
        }
    }
}
