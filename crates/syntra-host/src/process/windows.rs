use super::*;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::process::Child;
use ::windows::core::PCWSTR;
use ::windows::Win32::Foundation::HANDLE;
use ::windows::Win32::System::{Diagnostics::ProcessSnapshotting::*, JobObjects::*, Threading::*};

fn raw(h: &impl AsRawHandle) -> HANDLE {
    HANDLE(h.as_raw_handle())
}

fn limit(job: &OwnedHandle, flags: JOB_OBJECT_LIMIT) -> io::Result<()> {
    let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    info.BasicLimitInformation.LimitFlags = flags;
    // SAFETY: The job handle is valid and the limit buffer lives through the call.
    unsafe { SetInformationJobObject(raw(job), JobObjectExtendedLimitInformation, std::ptr::from_ref(&info).cast(), size_of_val(&info) as u32)? };
    Ok(())
}

fn job() -> io::Result<OwnedHandle> {
    // SAFETY: The unnamed handle is uniquely owned.
    let job = unsafe { OwnedHandle::from_raw_handle(CreateJobObjectW(None, PCWSTR::null())?.0) };
    limit(&job, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)?;
    Ok(job)
}

fn primary_thread(child: &Child) -> io::Result<u32> {
    let mut snapshot = HPSS::default();
    let mut marker = HPSSWALK::default();
    let mut entry = std::mem::MaybeUninit::<PSS_THREAD_ENTRY>::uninit();
    // SAFETY: The live child is suspended. The aligned entry including padding is zeroed before walking and both local handles are freed after use.
    unsafe {
        let mut status = PssCaptureSnapshot(raw(child), PSS_CAPTURE_THREADS, None, &mut snapshot);
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        status = PssWalkMarkerCreate(None, &mut marker);
        if status == 0 {
            entry.as_mut_ptr().write_bytes(0, 1);
            let bytes = std::slice::from_raw_parts_mut(entry.as_mut_ptr().cast(), size_of::<PSS_THREAD_ENTRY>());
            status = PssWalkSnapshot(snapshot, PSS_WALK_THREADS, marker, Some(bytes));
            PssWalkMarkerFree(marker);
        }
        PssFreeSnapshot(GetCurrentProcess(), snapshot);
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        Ok(entry.assume_init().ThreadId)
    }
}

fn resume(child: &Child, job: &OwnedHandle) -> io::Result<()> {
    // SAFETY: The thread handle is owned, its process is checked, and the job owns the suspended child before it can run.
    unsafe {
        AssignProcessToJobObject(raw(job), raw(child))?;
        let id = primary_thread(child)?;
        let thread = OwnedHandle::from_raw_handle(OpenThread(THREAD_SUSPEND_RESUME | THREAD_QUERY_LIMITED_INFORMATION, false, id)?.0);
        if GetProcessIdOfThread(raw(&thread)) != child.id() {
            return Err(io::Error::other("primary thread changed"));
        }
        if ResumeThread(raw(&thread)) == u32::MAX {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

pub(crate) struct Tree {
    pub child: Child,
    pub pid: u32,
    pub(crate) job: OwnedHandle,
    release: bool,
}

impl Tree {
    pub fn start(exe: &str, launch: &Launch, quiet: bool, isolated: bool) -> io::Result<Self> {
        let job = job()?;
        let mut cmd = command(exe, launch, isolated);
        piped(&mut cmd, quiet);
        let tree = Self::spawn(cmd, job, (CREATE_SUSPENDED | CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP).0)?;
        Ok(Self { release: launch.kimi_login(), ..tree })
    }

    pub(crate) fn interactive(cmd: Command) -> io::Result<Self> {
        Self::spawn(cmd, job()?, (CREATE_SUSPENDED | CREATE_NEW_CONSOLE).0)
    }

    fn spawn(mut cmd: Command, job: OwnedHandle, flags: u32) -> io::Result<Self> {
        let mut child = cmd.creation_flags(flags).spawn()?;
        if let Err(e) = resume(&child, &job) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
        Ok(Self { pid: child.id(), child, job, release: false })
    }
    pub fn stop(&mut self, force: bool) {
        self.release = false;
        if force {
            // SAFETY: The job is valid and owns only this process tree.
            unsafe {
                let _ = TerminateJobObject(raw(&self.job), 1);
            }
        }
    }
    pub fn poll(&mut self) -> io::Result<Option<Exit>> {
        let Some(status) = self.child.try_wait()? else { return Ok(None) };
        if self.release && limit(&self.job, JOB_OBJECT_LIMIT::default()).is_ok() {
            return Ok(Some(Exit { code: status.code(), signal: None, cleanup: Cleanup::Complete }));
        }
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
