use super::*;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows::core::BOOL;
use windows::Win32::Foundation::{FILETIME, HANDLE};
use windows::Win32::System::{JobObjects::*, ProcessStatus::*, Threading::*};

pub fn processors() -> Option<u32> {
    // SAFETY: ALL_PROCESSOR_GROUPS requests the complete machine capacity.
    let count = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) };
    (count != 0).then_some(count)
}

pub fn current() -> Option<Counters> {
    // SAFETY: The current process pseudo-handle never requires closing.
    read(std::process::id(), unsafe { GetCurrentProcess() })
}

fn ticks(time: FILETIME) -> u64 {
    u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)
}

fn read(pid: u32, handle: HANDLE) -> Option<Counters> {
    let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
    let mut memory = PROCESS_MEMORY_COUNTERS::default();
    // SAFETY: The caller keeps the process handle alive and all outputs are writable local structures.
    let resident = unsafe {
        GetProcessTimes(handle, &mut start, &mut end, &mut kernel, &mut user).ok()?;
        GetProcessMemoryInfo(handle, &mut memory, size_of::<PROCESS_MEMORY_COUNTERS>() as u32).ok().map(|()| memory.WorkingSetSize as u64)
    };
    (ticks(end) == 0).then_some(Counters { pid, started: ticks(start), cpu_ns: (ticks(kernel) + ticks(user)).saturating_mul(100), resident })
}

pub(super) struct Root(OwnedHandle);

#[repr(C)]
struct Members {
    assigned: u32,
    count: u32,
    ids: [usize; LIMIT],
}

impl Root {
    pub fn new(tree: &Tree) -> Option<Self> {
        Some(Self(tree.job.try_clone().ok()?))
    }

    pub fn collect(&self, process: ProcessId, sample: &mut Sample<'_>) -> Option<()> {
        let job = HANDLE(self.0.as_raw_handle());
        let mut members = Members { assigned: 0, count: 0, ids: [0; LIMIT] };
        // SAFETY: Members has the layout of JOBOBJECT_BASIC_PROCESS_ID_LIST with LIMIT aligned PID slots.
        unsafe {
            QueryInformationJobObject(Some(job), JobObjectBasicProcessIdList, std::ptr::from_mut(&mut members).cast(), size_of::<Members>() as u32, None).ok()?;
        }
        sample.snapshot.partial |= members.assigned != members.count;
        for &pid in members.ids.iter().take(members.count as usize) {
            if !sample.available() {
                break;
            }
            if let Some(counters) = member(pid as u32, job) {
                sample.add(process, counters);
            } else {
                sample.snapshot.partial = true;
            }
        }
        Some(())
    }
}

fn member(pid: u32, job: HANDLE) -> Option<Counters> {
    let mut owned = BOOL::default();
    // SAFETY: The new process handle is owned until after both membership and accounting queries.
    let process = unsafe {
        let process = OwnedHandle::from_raw_handle(OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, false, pid).ok()?.0);
        IsProcessInJob(HANDLE(process.as_raw_handle()), Some(job), &mut owned).ok()?;
        process
    };
    if !owned.as_bool() {
        return None;
    }
    read(pid, HANDLE(process.as_raw_handle()))
}
