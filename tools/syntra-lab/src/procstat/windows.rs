use super::Process;
use std::{collections::HashMap, io, mem::size_of, ptr};

type Handle = isize;

#[repr(C)]
struct Entry {
    size: u32,
    usage: u32,
    pid: u32,
    heap: usize,
    module: u32,
    threads: u32,
    parent: u32,
    priority: i32,
    flags: u32,
    name: [u16; 260],
}
#[repr(C)]
#[derive(Default)]
struct Memory {
    size: u32,
    faults: u32,
    peak: usize,
    working: usize,
    pools: [usize; 4],
    pagefile: usize,
    peak_pagefile: usize,
    private: usize,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> Handle;
    fn Process32FirstW(snapshot: Handle, entry: *mut Entry) -> i32;
    fn Process32NextW(snapshot: Handle, entry: *mut Entry) -> i32;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
    fn K32GetProcessMemoryInfo(process: Handle, info: *mut Memory, size: u32) -> i32;
    fn GetProcessHandleCount(process: Handle, count: *mut u32) -> i32;
    fn CloseHandle(handle: Handle) -> i32;
}

pub fn snapshot(_: u32, _: bool) -> io::Result<HashMap<u32, Process>> {
    let mut rows = HashMap::new();
    // SAFETY: Entry contains only integers and the snapshot is closed once after enumeration.
    unsafe {
        let handle = CreateToolhelp32Snapshot(2, 0);
        if handle == -1 {
            return Err(io::Error::last_os_error());
        }
        let mut entry: Entry = std::mem::zeroed();
        entry.size = size_of::<Entry>() as u32;
        let mut more = Process32FirstW(handle, &mut entry);
        while more != 0 {
            rows.insert(entry.pid, Process { pid: entry.pid, parent_pid: entry.parent, threads: entry.threads, ..Default::default() });
            more = Process32NextW(handle, &mut entry);
        }
        let error = io::Error::last_os_error();
        CloseHandle(handle);
        if error.raw_os_error() != Some(18) {
            return Err(error);
        }
    }
    gpu(&mut rows);
    Ok(rows)
}

pub fn sample(row: &mut Process) {
    // SAFETY: The live process handle and sized output buffers are valid for these synchronous queries.
    unsafe {
        let handle = OpenProcess(0x1000, 0, row.pid);
        if handle == 0 {
            return;
        }
        let size = size_of::<Memory>() as u32;
        let mut info = Memory { size, ..Default::default() };
        if K32GetProcessMemoryInfo(handle, &mut info, size) != 0 {
            row.private_bytes = Some(info.private as u64);
            row.working_set_bytes = Some(info.working as u64);
            row.peak_working_set_bytes = Some(info.peak as u64);
        }
        let mut count = 0;
        if GetProcessHandleCount(handle, &mut count) != 0 {
            row.handles = Some(count as u64);
        }
        CloseHandle(handle);
    }
}

#[repr(C)]
struct CounterValue {
    status: u32,
    value: i64,
}
#[repr(C)]
struct Item {
    name: *const u16,
    counter: CounterValue,
}

#[link(name = "pdh")]
unsafe extern "system" {
    fn PdhOpenQueryW(source: *const u16, data: usize, query: *mut Handle) -> u32;
    fn PdhAddEnglishCounterW(query: Handle, path: *const u16, data: usize, counter: *mut Handle) -> u32;
    fn PdhCollectQueryData(query: Handle) -> u32;
    fn PdhGetFormattedCounterArrayW(counter: Handle, format: u32, size: *mut u32, count: *mut u32, items: *mut Item) -> u32;
    fn PdhCloseQuery(query: Handle) -> u32;
}

fn gpu(rows: &mut HashMap<u32, Process>) {
    let mut query = 0;
    let mut counter = 0;
    let path: Vec<_> = r"\GPU Process Memory(*)\Total Committed".encode_utf16().chain([0]).collect();
    // SAFETY: PDH owns the counter until query close. Names point into the aligned array buffer on success.
    unsafe {
        if PdhOpenQueryW(ptr::null(), 0, &mut query) != 0 {
            return;
        }
        if PdhAddEnglishCounterW(query, path.as_ptr(), 0, &mut counter) == 0 && PdhCollectQueryData(query) == 0 {
            let mut bytes = 0;
            let mut count = 0;
            let large = 0x400;
            if PdhGetFormattedCounterArrayW(counter, large, &mut bytes, &mut count, ptr::null_mut()) == 0x800007d2 && bytes <= 16 * 1024 * 1024 {
                let mut buf = vec![0u64; (bytes as usize).div_ceil(8)];
                let items = buf.as_mut_ptr().cast::<Item>();
                if PdhGetFormattedCounterArrayW(counter, large, &mut bytes, &mut count, items) == 0 && count as usize <= buf.len() * 8 / size_of::<Item>() {
                    for item in std::slice::from_raw_parts(items, count as usize) {
                        if item.name.is_null() || item.counter.status > 1 || item.counter.value < 0 {
                            continue;
                        }
                        let mut name = String::new();
                        for i in 0..15 {
                            let c = *item.name.add(i);
                            if c == 0 {
                                break;
                            }
                            name.push(c as u8 as char);
                        }
                        if let Some(row) = name.strip_prefix("pid_").and_then(|s| s.split('_').next()).and_then(|s| s.parse::<u32>().ok()).and_then(|pid| rows.get_mut(&pid)) {
                            *row.gpu_bytes.get_or_insert(0) += item.counter.value as u64;
                        }
                    }
                }
            }
        }
        PdhCloseQuery(query);
    }
}
