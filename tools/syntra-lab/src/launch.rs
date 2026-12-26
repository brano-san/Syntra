use syntra_lab::{
    procstat,
    seed::{MARKER, Seed},
};
use std::{
    fs, io,
    os::windows::io::AsRawHandle,
    path::Path,
    process::{Child, Command},
    time::{Duration, Instant, SystemTime},
};

type Handle = isize;
type Callback = unsafe extern "system" fn(Handle, isize) -> i32;

#[link(name = "winmm")]
unsafe extern "system" {
    fn timeBeginPeriod(ms: u32) -> u32;
    fn timeEndPeriod(ms: u32) -> u32;
}

struct Precision;
impl Drop for Precision {
    fn drop(&mut self) {
        // SAFETY: Each guard balances one successful request with the same period.
        unsafe { timeEndPeriod(1) };
    }
}

#[link(name = "user32")]
unsafe extern "system" {
    fn EnumWindows(callback: Callback, data: isize) -> i32;
    fn GetWindowThreadProcessId(window: Handle, pid: *mut u32) -> u32;
    fn GetClassNameW(window: Handle, name: *mut u16, count: i32) -> i32;
    fn IsWindowVisible(window: Handle) -> i32;
    fn PostMessageW(window: Handle, message: u32, w: usize, l: isize) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn WaitForSingleObject(handle: Handle, ms: u32) -> u32;
    fn GetProcessTimes(handle: Handle, created: *mut u64, exited: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
}

struct Window {
    pid: u32,
    hwnd: Handle,
}

fn owns(pid: u32, hwnd: Handle) -> bool {
    let mut owner = 0;
    let mut name = [0; 48];
    // SAFETY: Both output buffers live across the synchronous calls and the class buffer length is in wide characters.
    unsafe {
        let tid = GetWindowThreadProcessId(hwnd, &mut owner);
        if tid == 0 || owner != pid {
            return false;
        }
        let len = GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32);
        len > 0 && name[..len as usize].iter().copied().eq(format!("Syntra-{tid}").encode_utf16())
    }
}

unsafe extern "system" fn find(hwnd: Handle, data: isize) -> i32 {
    // SAFETY: EnumWindows runs synchronously with a unique pointer to a live Window.
    let window = unsafe { &mut *(data as *mut Window) };
    if owns(window.pid, hwnd) {
        window.hwnd = hwnd;
        return 0;
    }
    1
}

impl Window {
    fn locate(&mut self) {
        self.hwnd = 0;
        // SAFETY: find receives this reference only during synchronous enumeration.
        unsafe { EnumWindows(find, std::ptr::from_mut(self) as isize) };
    }

    fn close(&mut self, child: &mut Child) -> io::Result<()> {
        if child.try_wait()?.is_some() {
            return Err(io::Error::other("Syntra exited before WM_CLOSE"));
        }
        if self.hwnd == 0 {
            self.locate();
        }
        if !owns(self.pid, self.hwnd) {
            return Err(io::Error::other(format!("no Syntra window for child {}", self.pid)));
        }
        // SAFETY: The child handle pins its process identity. WM_CLOSE carries no pointers.
        if unsafe { PostMessageW(self.hwnd, 0x0010, 0, 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        if !exited(child, 6000)? {
            return Err(io::Error::new(io::ErrorKind::TimedOut, format!("child {} did not close", self.pid)));
        }
        let status = child.wait()?;
        if !status.success() {
            return Err(io::Error::other(format!("Syntra exited with {status}")));
        }
        Ok(())
    }
}

fn exited(child: &Child, ms: u32) -> io::Result<bool> {
    // SAFETY: child owns the process handle throughout the bounded wait.
    match unsafe { WaitForSingleObject(child.as_raw_handle() as Handle, ms) } {
        0 => Ok(true),
        258 => Ok(false),
        _ => Err(io::Error::last_os_error()),
    }
}

fn times(child: &Child) -> io::Result<(u64, SystemTime)> {
    let (mut created, mut exit, mut kernel, mut user) = (0, 0, 0, 0);
    // SAFETY: All four output slots fit FILETIME and child keeps the process handle alive.
    if unsafe { GetProcessTimes(child.as_raw_handle() as Handle, &mut created, &mut exit, &mut kernel, &mut user) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let epoch = 116_444_736_000_000_000;
    Ok((kernel + user, SystemTime::UNIX_EPOCH + Duration::from_nanos(created.saturating_sub(epoch) * 100)))
}

fn measure(child: &Child, window: &mut Window, start: Instant, precision: Option<Precision>) -> io::Result<serde_json::Value> {
    let mut lower = Duration::ZERO;
    loop {
        if window.hwnd == 0 {
            window.locate();
        }
        let before = start.elapsed();
        // SAFETY: IsWindowVisible accepts a window handle and does not dereference caller memory.
        if window.hwnd != 0 && unsafe { IsWindowVisible(window.hwnd) } != 0 {
            break;
        }
        if before > Duration::from_secs(8) {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "first frame"));
        }
        if exited(child, 1)? {
            return Err(io::Error::other("Syntra exited during launch"));
        }
        if window.hwnd != 0 {
            lower = before;
        }
    }
    let first = start.elapsed();
    let visible = SystemTime::now();
    drop(precision);
    if exited(child, 2000)? {
        return Err(io::Error::other("Syntra exited during settling"));
    }
    let memory = procstat::process(child.id())?;
    let idle = Instant::now();
    let (base, created) = times(child)?;
    if exited(child, 2000)? {
        return Err(io::Error::other("Syntra exited during idle"));
    }
    let delta = times(child)?.0.saturating_sub(base);
    let elapsed = idle.elapsed();
    if memory.private_bytes.is_none() || memory.working_set_bytes.is_none() {
        return Err(io::Error::other("missing process memory counters"));
    }
    Ok(serde_json::json!({
        "first_visible_ms": first.as_secs_f64()*1000., "last_hidden_ms": lower.as_secs_f64()*1000.,
        "process_to_visible_ms": visible.duration_since(created).ok().map(|d| d.as_secs_f64()*1000.),
        "idle_ms": elapsed.as_secs_f64()*1000., "idle_cpu_ms": delta as f64/10000.,
        "idle_cpu_flat": delta == 0, "memory_2s": memory,
    }))
}

pub fn run(exe: &Path, folder: &Path) -> io::Result<()> {
    let folder = fs::canonicalize(folder)?;
    if fs::read_dir(&folder)?.next().transpose()?.is_some() {
        let _: Seed = serde_json::from_slice(&fs::read(folder.join(MARKER))?)?;
        if !folder.join("syntra.db").is_file() {
            return Err(io::Error::new(io::ErrorKind::NotFound, "missing seed database"));
        }
    }
    let mut cmd = Command::new(exe);
    cmd.env("SYNTRA_DATA", folder).env("SYNTRA_DISABLE_WSL_DISCOVERY", "1");
    // SAFETY: This process requests one millisecond precision only while observing window creation.
    let precision = if unsafe { timeBeginPeriod(1) } == 0 { Some(Precision) } else { None };
    let start = Instant::now();
    let mut child = cmd.spawn()?;
    let spawn = start.elapsed();
    let mut window = Window { pid: child.id(), hwnd: 0 };
    let report = measure(&child, &mut window, start, precision);
    window.close(&mut child)?;
    let mut report = report?;
    report["spawn_ms"] = (spawn.as_secs_f64() * 1000.).into();
    report["binary_bytes"] = fs::metadata(exe)?.len().into();
    println!("{report}");
    Ok(())
}
