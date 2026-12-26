#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::panic)]
use syntra_core::target::WslTarget;
use syntra_host::{client::HostEvent, proto::*, wsl};
use std::{
    process::Command,
    sync::mpsc::{Receiver, channel},
    time::{Duration, Instant},
};

const PATIENCE: Duration = Duration::from_secs(20);

fn spread(name: &str, mut samples: Vec<Duration>) {
    samples.sort();
    let at = |share: f64| samples[((samples.len() - 1) as f64 * share).round() as usize].as_secs_f64() * 1000.;
    println!("{name:<28} n={:<5} p50={:.3} ms p95={:.3} ms max={:.3} ms", samples.len(), at(0.5), at(0.95), at(1.));
}

fn reply(events: &Receiver<HostEvent>) -> Reply {
    loop {
        if let HostEvent::Reply { result, .. } = events.recv_timeout(PATIENCE).unwrap() {
            return result.unwrap_or_else(|e| panic!("{e:?}"));
        }
    }
}

#[test]
#[ignore = "needs SYNTRA_WSL=<distribution> and SYNTRA_HELPER=<path of an installed syntra-hostd there>"]
fn helper_start_latency_and_memory() {
    let distro = std::env::var("SYNTRA_WSL").unwrap();
    let helper = std::env::var("SYNTRA_HELPER").unwrap();
    let found = wsl::list().unwrap().into_iter().find(|d| d.name == distro).unwrap();
    let target = WslTarget { registration: found.registration.into(), user: wsl::default_user(&distro).unwrap().into(), distro: distro.as_str().into() };
    let mut starts = Vec::new();
    for round in 0..11 {
        let (sender, events) = channel();
        let begun = Instant::now();
        let host = wsl::start(&target, &helper, Box::new(move |event| drop(sender.send(event)))).unwrap();
        while !matches!(events.recv_timeout(PATIENCE).unwrap(), HostEvent::Ready(_)) {}
        starts.push(begun.elapsed());
        if round == 10 {
            let mut trips = Vec::new();
            for _ in 0..2000 {
                let begun = Instant::now();
                host.request(Request::Stat { path: "/etc/hostname".into(), base: None });
                reply(&events);
                trips.push(begun.elapsed());
            }
            spread("stat round trip", trips);
            let mut reads = Vec::new();
            for _ in 0..200 {
                let begun = Instant::now();
                host.request(Request::Read { path: helper.clone(), offset: 0, limit: 65536 });
                reply(&events);
                reads.push(begun.elapsed());
            }
            spread("read of 64 KiB", reads);
            let memory = Command::new("wsl.exe").args(["-d", &distro, "--exec", "ps", "-C", "syntra-hostd", "-o", "rss=,nlwp=,cputimes="]).output().unwrap();
            println!("helper rss KiB, threads, cpu s: {}", String::from_utf8_lossy(&memory.stdout).trim());
        }
        assert!(host.shutdown(Duration::from_secs(2)));
    }
    spread("helper start to ready", starts);
}
