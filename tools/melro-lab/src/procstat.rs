use std::{
    io::{self, Write},
    collections::HashSet,
};

#[cfg(target_os = "linux")]
#[path = "procstat/linux.rs"]
mod os;
#[cfg(windows)]
#[path = "procstat/windows.rs"]
mod os;

#[derive(Default, serde::Serialize)]
pub struct Process {
    pub pid: u32,
    parent_pid: u32,
    threads: u32,
    pub private_bytes: Option<u64>,
    pub working_set_bytes: Option<u64>,
    peak_working_set_bytes: Option<u64>,
    handles: Option<u64>,
    gpu_bytes: Option<u64>,
}

pub fn memory(pid: u32) -> Process {
    let mut row = Process { pid, ..Default::default() };
    os::sample(&mut row);
    row
}

pub fn process(pid: u32) -> io::Result<Process> {
    let mut row = os::snapshot(pid, false)?.remove(&pid).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("process {pid} not found")))?;
    os::sample(&mut row);
    Ok(row)
}

pub fn processes(root: u32, tree: bool) -> io::Result<Vec<Process>> {
    let mut processes = os::snapshot(root, tree)?;
    let mut order = vec![root];
    let mut seen = HashSet::from([root]);
    let mut rows = Vec::new();
    let mut at = 0;
    while at < order.len() {
        let pid = order[at];
        at += 1;
        let mut row = processes.remove(&pid).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("process {pid} not found")))?;
        if tree {
            let from = order.len();
            for p in processes.values().filter(|p| p.parent_pid == pid) {
                if seen.insert(p.pid) {
                    order.push(p.pid);
                }
            }
            order[from..].sort_unstable();
        }
        os::sample(&mut row);
        rows.push(row);
    }
    Ok(rows)
}

pub fn run(root: u32, tree: bool) -> io::Result<()> {
    let mut out = io::stdout().lock();
    for row in processes(root, tree)? {
        serde_json::to_writer(&mut out, &row)?;
        writeln!(out)?;
    }
    Ok(())
}
