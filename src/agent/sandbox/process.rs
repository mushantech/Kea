//! Own a sandbox process group until it has exited. Dropping a pending
//! async tool (including Ctrl+C) reaps it before releasing the project lock.
use crate::error::Result;
#[cfg(unix)]
use rustix::process::{Pid, Signal, kill_process_group};
use std::{
    process::{Command, ExitStatus},
    time::{Duration, Instant},
};

#[cfg(unix)]
use std::{os::unix::process::CommandExt, process::Child};
#[cfg(windows)]
type Child = Box<dyn process_wrap::std::ChildWrapper>;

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
    pub fn spawn(command: Command, _unit: String, timeout: Duration) -> std::io::Result<Self> {
        #[cfg(unix)]
        let child = {
            let mut command = command;
            command.process_group(0).spawn()?
        };
        #[cfg(windows)]
        let child = {
            use process_wrap::std::{CommandWrap, CreationFlags, JobObject, KillOnDrop};
            // Assign before resuming the primary thread so children can never
            // outlive their tool invocation on cancellation or process exit.
            let mut wrapped = CommandWrap::from(command);
            wrapped
                .wrap(CreationFlags(crate::runtime::NO_WINDOW))
                .wrap(JobObject)
                .wrap(KillOnDrop);
            wrapped.spawn()?
        };
        Ok(Self {
            child,
            #[cfg(target_os = "linux")]
            unit: _unit,
            started: Instant::now(),
            timeout,
            closed: false,
        })
    }
    fn close(&mut self, status: Option<ExitStatus>) -> std::io::Result<ExitStatus> {
        #[cfg(windows)]
        if status.is_none() {
            let _ = self.child.start_kill();
        }
        #[cfg(unix)]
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
