#![allow(clippy::unwrap_used)]
use super::*;

fn reading(pid: u32, started: u64, cpu_ns: u64) -> Counters {
    Counters { pid, started, cpu_ns, resident: Some(12_000_000) }
}

#[test]
fn process_usage_counts_shared_workers_once_and_resets_reused_pids() {
    let now = Instant::now();
    let mut deltas = Deltas::default();
    let sample = |deltas: &mut Deltas, t: u64, start: u64, ns: u64| {
        let mut data = Reading::default();
        for (host, agent) in [(1, ProviderKind::Codex), (1, ProviderKind::Codex), (2, ProviderKind::Claude), (2, ProviderKind::Claude)] {
            deltas.record(&mut data, now + Duration::from_secs(t), Some(4), Some(ConnectionId(host)), Some((agent, ConnectionId(host + 10))), reading(42, start, ns));
        }
        data.finish()
    };
    let cold = sample(&mut deltas, 0, 100, 50);
    assert_eq!(cold.total, Resources { cpu_percent: None, ram_mb: Some(24) });
    assert!(cold.partial);
    let warm = sample(&mut deltas, 2, 100, 2_000_000_050);
    assert_eq!(warm.total, Resources { cpu_percent: Some(50), ram_mb: Some(24) });
    assert_eq!(warm.agents.len(), 2);
    assert!(warm.agents.iter().all(|(_, row)| row.cpu_percent == Some(25) && row.ram_mb == Some(12)));
    assert!(!warm.partial);
    assert_eq!(sample(&mut deltas, 4, 101, 3_000_000_050), cold);
    assert_eq!(sample(&mut deltas, 6, 101, 0), cold);
    assert_eq!(sample(&mut deltas, 20, 101, 100), cold);
}

#[test]
fn process_usage_separates_claude_processes_and_keeps_their_sum() {
    let now = Instant::now();
    let mut deltas = Deltas::default();
    let mut data = ProcessUsage::default();
    for t in [0, 2] {
        let mut next = Reading::default();
        for (process, owner, load) in [(1, (ProviderKind::Claude, 21), 1), (2, (ProviderKind::Claude, 22), 3), (3, (ProviderKind::Claude, 22), 1), (4, (ProviderKind::Codex, 23), 2)] {
            deltas.record(&mut next, now + Duration::from_secs(t), Some(4), Some(ConnectionId(1)), Some((owner.0, ConnectionId(owner.1))), reading(process, 100, t * load * 400_000_000));
        }
        data = next.finish();
    }
    let row = |cpu, ram| Resources { cpu_percent: Some(cpu), ram_mb: Some(ram) };
    assert_eq!(data.processes, [(ProviderKind::Claude, ConnectionId(21), row(10, 12)), (ProviderKind::Claude, ConnectionId(22), row(40, 24)), (ProviderKind::Codex, ConnectionId(23), row(20, 12))]);
    assert_eq!(data.agents, [(ProviderKind::Claude, row(50, 36)), (ProviderKind::Codex, row(20, 12))]);
    assert_eq!(data.total, row(70, 48));
}

#[derive(Default)]
struct Wake(AtomicU32);

impl Waker for Wake {
    fn wake(&self) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

#[test]
fn process_usage_starts_cold_and_does_not_connect_hosts() {
    let hosts = Hosts::new(bounded(1).0);
    let wake = Arc::new(Wake::default());
    for _ in 0..2 {
        let monitor = Monitor::start(hosts.clone(), wake.clone()).unwrap();
        let data = monitor.samples.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(data.total.cpu_percent, None);
        assert!(data.syntra.ram_mb.is_some());
        assert_eq!(data.total, data.syntra);
        assert!(data.agents.is_empty());
    }
    assert!(held(&hosts.0.links).is_empty());
    assert!(held(&hosts.0.files).is_none());
}

#[test]
#[ignore = "measure monitor sample overhead without active hosts"]
fn process_usage_overhead() {
    let hosts = Hosts::new(bounded(1).0);
    let mut deltas = Deltas::default();
    for enabled in [false, true] {
        let mut micros = Vec::new();
        for _ in 0..1000 {
            let at = Instant::now();
            if std::hint::black_box(enabled) {
                std::hint::black_box(deltas.sample(&hosts));
            }
            micros.push(at.elapsed().as_nanos() as f64 / 1000.);
        }
        micros.sort_by(f64::total_cmp);
        eprintln!("process_usage enabled={enabled} median={}us p95={}us", micros[500], micros[950]);
    }
}
