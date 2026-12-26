use super::Process;
use std::{
    collections::{HashMap, HashSet},
    fs, io,
};

fn field<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    s.lines().find_map(|line| line.strip_prefix(name)).map(str::trim)
}

fn kib(s: &str, name: &str) -> Option<u64> {
    field(s, name)?.split_whitespace().next()?.parse::<u64>().ok()?.checked_mul(1024)
}

pub fn snapshot(root: u32, tree: bool) -> io::Result<HashMap<u32, Process>> {
    let mut rows = HashMap::new();
    for entry in fs::read_dir("/proc")? {
        let entry = entry?;
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else { continue };
        if !tree && pid != root {
            continue;
        }
        let status = match fs::read_to_string(entry.path().join("status")) {
            Ok(s) => s,
            Err(e) if pid == root => return Err(e),
            Err(_) => continue,
        };
        let number = |name| field(&status, name).and_then(|v| v.parse().ok()).unwrap_or_default();
        rows.insert(pid, Process { pid, parent_pid: number("PPid:"), threads: number("Threads:"), working_set_bytes: kib(&status, "VmRSS:"), peak_working_set_bytes: kib(&status, "VmHWM:"), ..Default::default() });
    }
    Ok(rows)
}

pub fn sample(p: &mut Process) {
    let path = format!("/proc/{}", p.pid);
    if let Ok(s) = fs::read_to_string(format!("{path}/smaps_rollup")) {
        p.private_bytes = kib(&s, "Private_Clean:").zip(kib(&s, "Private_Dirty:")).map(|(clean, dirty)| clean + dirty + kib(&s, "Private_Hugetlb:").unwrap_or_default());
        p.working_set_bytes = kib(&s, "Rss:").or(p.working_set_bytes);
    }
    let Ok(fds) = fs::read_dir(format!("{path}/fd")) else { return };
    let mut count = 0;
    let mut clients = HashSet::new();
    for fd in fds.flatten() {
        count += 1;
        if !fs::read_link(fd.path()).is_ok_and(|link| link.starts_with("/dev/dri")) {
            continue;
        }
        let Ok(info) = fs::read_to_string(format!("{path}/fdinfo/{}", fd.file_name().to_string_lossy())) else { continue };
        if let Some(client) = field(&info, "drm-client-id:") {
            if !clients.insert((field(&info, "drm-pdev:").unwrap_or_default().to_owned(), client.to_owned())) {
                continue;
            }
        }
        let prefix = if info.contains("drm-resident-") { "drm-resident-" } else { "drm-memory-" };
        for line in info.lines().filter(|l| l.starts_with(prefix)) {
            let Some((_, value)) = line.split_once(':') else { continue };
            let mut fields = value.split_whitespace();
            if let Some(size) = fields.next().and_then(|v| v.parse::<u64>().ok()) {
                let multiplier = match fields.next() {
                    Some("KiB") => 1024,
                    Some("MiB") => 1024 * 1024,
                    Some("bytes") | None => 1,
                    _ => continue,
                };
                *p.gpu_bytes.get_or_insert(0) += size * multiplier;
            }
        }
    }
    p.handles = Some(count);
}
