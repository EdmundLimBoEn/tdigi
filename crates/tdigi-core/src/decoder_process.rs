//! Platform-specific containment of the decoder and its descendants.
use std::{
    io,
    process::{Child, Command},
};

#[cfg(unix)]
pub struct ProcessTree(u32);

#[cfg(unix)]
impl ProcessTree {
    pub fn spawn(command: &mut Command) -> io::Result<(Child, Self)> {
        use std::os::unix::process::CommandExt;
        let child = command.process_group(0).spawn()?;
        let tree = Self(child.id());
        Ok((child, tree))
    }

    pub fn terminate(self) -> io::Result<()> {
        // SAFETY: the negative PID identifies the dedicated group created at spawn.
        if unsafe { libc::kill(-(self.0 as libc::pid_t), libc::SIGKILL) } == 0 {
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
            process::CommandExt,
        },
        ptr::null,
    };
    use windows_sys::Win32::{
        Foundation::{HANDLE, INVALID_HANDLE_VALUE},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First,
                Thread32Next,
            },
            JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
                SetInformationJobObject, TerminateJobObject,
            },
            Threading::{CREATE_SUSPENDED, OpenThread, ResumeThread, THREAD_SUSPEND_RESUME},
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
            // SAFETY: both owned handles remain live for this call.
            let result =
                if unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) }
                    == 0
                {
                    Err(io::Error::last_os_error())
                } else {
                    resume_primary_thread(child.id())
                };
            if let Err(error) = result {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
            Ok((child, Self(job)))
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

    fn resume_primary_thread(pid: u32) -> io::Result<()> {
        // std::process::Child does not expose the initial thread handle. A suspended
        // process has only its initial thread; find it by the still-live process ID.
        // SAFETY: this snapshot requests only system thread entries.
        let snapshot = checked_handle(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) })?;
        let mut entry = THREADENTRY32 {
            dwSize: size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        // SAFETY: entry is initialized with its size and the snapshot is live.
        unsafe {
            if Thread32First(snapshot.as_raw_handle(), &mut entry) == 0 {
                return Err(io::Error::last_os_error());
            }
            loop {
                if entry.th32OwnerProcessID == pid {
                    let handle =
                        checked_handle(OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID))?;
                    if ResumeThread(handle.as_raw_handle()) == u32::MAX {
                        return Err(io::Error::last_os_error());
                    }
                    return Ok(());
                }
                entry.dwSize = size_of::<THREADENTRY32>() as u32;
                if Thread32Next(snapshot.as_raw_handle(), &mut entry) == 0 {
                    return Err(io::Error::last_os_error());
                }
            }
        }
    }
}
