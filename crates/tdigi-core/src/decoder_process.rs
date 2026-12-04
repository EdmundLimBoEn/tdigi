//! Platform-specific containment of the decoder and its descendants.
use std::{
    io,
    process::{Child, Command},
};

#[cfg(unix)]
pub struct ProcessTree {
    pid: u32,
    reaped: bool,
}

#[cfg(unix)]
impl ProcessTree {
    pub fn spawn(command: &mut Command) -> io::Result<(Child, Self)> {
        use std::os::unix::process::CommandExt;
        // With SIGCHLD ignored the kernel reaps children itself, so the group ID would
        // not stay reserved until `terminate`. The process must also keep SIGCHLD at its
        // default for the decoder's lifetime; a later change is only detected on the next poll.
        // SAFETY: an all-zero sigaction is valid; a null new action only queries.
        let mut current: libc::sigaction = unsafe { std::mem::zeroed() };
        if unsafe { libc::sigaction(libc::SIGCHLD, std::ptr::null(), &mut current) } != 0 {
            return Err(io::Error::last_os_error());
        }
        if current.sa_sigaction == libc::SIG_IGN || current.sa_flags & libc::SA_NOCLDWAIT != 0 {
            return Err(io::Error::other(
                "SIGCHLD is ignored by the launching process; restore its default disposition",
            ));
        }
        let child = command.process_group(0).spawn()?;
        let tree = Self {
            pid: child.id(),
            reaped: false,
        };
        Ok((child, tree))
    }

    /// Report exit without reaping, so the group ID stays reserved until `terminate`.
    pub fn has_exited(&mut self, _child: &mut Child) -> io::Result<bool> {
        // SAFETY: an all-zero siginfo_t is valid; waitid only writes into it.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        // SAFETY: self.pid is our unreaped child; WNOWAIT leaves it waitable.
        let result = unsafe {
            libc::waitid(
                libc::P_PID,
                self.pid as libc::id_t,
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        if result != 0 {
            let error = io::Error::last_os_error();
            self.reaped = error.raw_os_error() == Some(libc::ECHILD);
            return Err(error);
        }
        // SAFETY: waitid filled info; si_pid stays zero when no child has exited.
        Ok(unsafe { info.si_pid() } != 0)
    }

    /// True once the kernel reaped the leader behind our back; its PID and group ID
    /// may then belong to unrelated processes.
    pub fn reaped(&self) -> bool {
        self.reaped
    }

    pub fn terminate(self) -> io::Result<()> {
        if self.reaped {
            return Ok(());
        }
        // SAFETY: the negative PID identifies the dedicated group created at spawn.
        if unsafe { libc::kill(-(self.pid as libc::pid_t), libc::SIGKILL) } == 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(libc::ESRCH) {
            Ok(())
        } else {
            Err(error)
        }
    }
}

#[cfg(windows)]
pub use windows::ProcessTree;

#[cfg(windows)]
mod windows {
    use super::*;
    use std::{
        mem::size_of,
        os::windows::{
            io::{AsRawHandle, FromRawHandle, OwnedHandle},
            process::{ChildExt, CommandExt},
        },
        ptr::null,
    };
    use windows_sys::Win32::{
        Foundation::{HANDLE, INVALID_HANDLE_VALUE},
        System::{
            JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
                SetInformationJobObject, TerminateJobObject,
            },
            Threading::{CREATE_SUSPENDED, ResumeThread},
        },
    };

    pub struct ProcessTree(OwnedHandle);

    fn checked_handle(handle: HANDLE) -> io::Result<OwnedHandle> {
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            Err(io::Error::last_os_error())
        } else {
            // SAFETY: callers transfer a newly created, valid, owned Win32 handle.
            Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
        }
    }

    impl ProcessTree {
        pub fn spawn(command: &mut Command) -> io::Result<(Child, Self)> {
            // SAFETY: null attributes/name create an anonymous, non-inheritable job.
            let job = checked_handle(unsafe { CreateJobObjectW(null(), null()) })?;
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            // SAFETY: job is valid and limits has the size/layout required by this information class.
            if unsafe {
                SetInformationJobObject(
                    job.as_raw_handle(),
                    JobObjectExtendedLimitInformation,
                    (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                )
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
            // Prevent a fast wrapper from spawning children before being assigned to its job.
            let mut child = command.creation_flags(CREATE_SUSPENDED).spawn()?;
            // SAFETY: the job, process and main thread handles all remain live for these calls.
            let started = unsafe {
                AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) != 0
                    && ResumeThread(child.main_thread_handle().as_raw_handle()) != u32::MAX
            };
            let result = if started {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            };
            if let Err(error) = result {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
            Ok((child, Self(job)))
        }

        pub fn has_exited(&mut self, child: &mut Child) -> io::Result<bool> {
            Ok(child.try_wait()?.is_some())
        }

        pub fn reaped(&self) -> bool {
            false
        }

        pub fn terminate(self) -> io::Result<()> {
            // SAFETY: this is our live job handle, containing only the decoder tree.
            if unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) } == 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    const IGNORED_CHILD: &str = "decoder_process::tests::rejects_spawn_when_sigchld_ignored";
    /// Distinguishes a passing helper from a harness run that matched no test.
    const HELPER_PASSED: i32 = 73;

    #[test]
    #[ignore = "run by inherited_sigchld_ignore_is_rejected with SIGCHLD ignored"]
    fn rejects_spawn_when_sigchld_ignored() {
        let Err(error) = ProcessTree::spawn(&mut Command::new("true")) else {
            panic!("spawn succeeded with SIGCHLD ignored");
        };
        assert!(error.to_string().contains("SIGCHLD"), "{error}");
        std::process::exit(HELPER_PASSED);
    }

    #[test]
    fn inherited_sigchld_ignore_is_rejected() {
        use std::os::unix::process::CommandExt;
        // Ignored dispositions survive exec; isolate them from the shared test process.
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.args([IGNORED_CHILD, "--exact", "--ignored", "--test-threads=1"]);
        // SAFETY: signal() is async-signal-safe and runs in the forked child only.
        unsafe {
            command.pre_exec(|| {
                libc::signal(libc::SIGCHLD, libc::SIG_IGN);
                Ok(())
            });
        }
        let status = command.status().unwrap();
        assert_eq!(status.code(), Some(HELPER_PASSED));
    }
}
