use super::*;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::process::Child;
use ::windows::core::PCWSTR;
use ::windows::Win32::Foundation::HANDLE;
use ::windows::Win32::System::{Diagnostics::ToolHelp::*, JobObjects::*, Threading::*};

fn raw(h: &impl AsRawHandle) -> HANDLE {
    HANDLE(h.as_raw_handle())
}

fn job() -> io::Result<OwnedHandle> {
    let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: The unnamed handle is uniquely owned and the limit buffer lives through the call.
    unsafe {
        let job = OwnedHandle::from_raw_handle(CreateJobObjectW(None, PCWSTR::null())?.0);
        SetInformationJobObject(raw(&job), JobObjectExtendedLimitInformation, std::ptr::from_ref(&info).cast(), size_of_val(&info) as u32)?;
        Ok(job)
    }
}

fn resume(child: &Child, job: &OwnedHandle) -> io::Result<()> {
    let mut entry = THREADENTRY32 { dwSize: size_of::<THREADENTRY32>() as u32, ..Default::default() };
    // SAFETY: The suspended process has a single primary thread, and all handles stay live during enumeration and resume.
    unsafe {
        AssignProcessToJobObject(raw(job), raw(child))?;
        let snapshot = OwnedHandle::from_raw_handle(CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0)?.0);
        Thread32First(raw(&snapshot), &mut entry)?;
        loop {
            if entry.th32OwnerProcessID == child.id() {
                let thread = OwnedHandle::from_raw_handle(OpenThread(THREAD_SUSPEND_RESUME, false, entry.th32ThreadID)?.0);
                if ResumeThread(raw(&thread)) == u32::MAX {
                    return Err(io::Error::last_os_error());
                }
                return Ok(());
            }
            entry.dwSize = size_of::<THREADENTRY32>() as u32;
            Thread32Next(raw(&snapshot), &mut entry)?;
        }
    }
}

pub(crate) struct Tree {
    pub child: Child,
    pub pid: u32,
    job: OwnedHandle,
}

impl Tree {
    pub fn start(exe: &str, launch: &Launch, quiet: bool) -> io::Result<Self> {
        let job = job()?;
        let mut cmd = command(exe, launch);
        piped(&mut cmd, quiet);
        let mut child = cmd.creation_flags((CREATE_SUSPENDED | CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP).0).spawn()?;
        if let Err(e) = resume(&child, &job) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
        Ok(Self { pid: child.id(), child, job })
    }
    pub fn stop(&mut self, force: bool) {
        if force {
            // SAFETY: The job is valid and owns only this process tree.
            unsafe {
                let _ = TerminateJobObject(raw(&self.job), 1);
            }
        }
    }
    pub fn poll(&mut self) -> io::Result<Option<Exit>> {
        let Some(status) = self.child.try_wait()? else { return Ok(None) };
        self.stop(true);
        let deadline = Instant::now() + Duration::from_millis(400);
        let cleanup = loop {
            let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
            // SAFETY: Writable accounting structure and size correspond to the requested class.
            let result = unsafe { QueryInformationJobObject(Some(raw(&self.job)), JobObjectBasicAccountingInformation, std::ptr::from_mut(&mut info).cast(), size_of_val(&info) as u32, None) };
            if result.is_err() {
                break Cleanup::Unknown;
            }
            if info.ActiveProcesses == 0 {
                break Cleanup::Complete;
            }
            if Instant::now() >= deadline {
                break Cleanup::Left(info.ActiveProcesses);
            }
            std::thread::park_timeout(Duration::from_millis(5));
        };
        Ok(Some(Exit { code: status.code(), signal: None, cleanup }))
    }
}
