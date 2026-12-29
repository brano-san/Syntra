use super::*;
use std::collections::{BTreeMap, HashSet};
use syntra_gfx::shell::Waker;
use syntra_host::usage::{self, Counters};
use syntra_ui::model::{ProcessUsage, Resources};

const INTERVAL: Duration = Duration::from_secs(2);

pub(crate) struct Monitor {
    samples: Receiver<ProcessUsage>,
    _lifetime: Sender<()>,
}

impl Monitor {
    pub fn start(hosts: Hosts, waker: Arc<dyn Waker>) -> std::io::Result<Self> {
        let (lifetime, stop) = bounded::<()>(0);
        let (tx, samples) = bounded(1);
        thread::Builder::new().name("process-usage".into()).spawn(move || {
            let mut deltas = Deltas::default();
            let mut last = None;
            loop {
                let start = Instant::now();
                let next = deltas.sample(&hosts);
                if last.as_ref() != Some(&next) && tx.try_send(next.clone()).is_ok() {
                    last = Some(next);
                    waker.wake();
                }
                if !matches!(stop.recv_timeout(INTERVAL.saturating_sub(start.elapsed())), Err(RecvTimeoutError::Timeout)) {
                    break;
                }
            }
        })?;
        Ok(Self { samples, _lifetime: lifetime })
    }

    pub fn receive(&self) -> Option<ProcessUsage> {
        self.samples.try_recv().ok()
    }
}

type Owner = (ProviderKind, ConnectionId);

struct Source {
    generation: ConnectionId,
    handle: HostHandle,
    requests: Requests,
    owners: HashMap<ProcessId, Owner>,
}

fn sources(hosts: &Hosts) -> Vec<Source> {
    let mut sources = Vec::new();
    for (&generation, link) in held(&hosts.0.links).iter() {
        if link.active && (cfg!(unix) || !link.target.is_local() || !link.processes.is_empty()) {
            if let Some(handle) = &link.handle {
                sources.push(Source { generation, handle: handle.clone(), requests: link.requests.clone(), owners: link.processes.iter().map(|(&connection, &(process, provider))| (process, (provider, connection))).collect() });
            }
        }
    }
    #[cfg(unix)]
    if let Some(files) = held(&hosts.0.files).as_ref().filter(|f| f.handle.generation() != 0) {
        sources.push(Source { generation: ConnectionId(0), handle: files.handle.clone(), requests: files.requests.clone(), owners: HashMap::new() });
    }
    sources
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Identity {
    host: Option<ConnectionId>,
    pid: u32,
    started: u64,
}

#[derive(Default)]
struct Deltas {
    previous: HashMap<Identity, (Instant, u64)>,
}

#[derive(Default)]
struct Sum {
    cpu: Option<f64>,
    ram: Option<u64>,
}

impl Sum {
    fn add(&mut self, cpu: Option<f64>, ram: Option<u64>) {
        if let Some(cpu) = cpu {
            *self.cpu.get_or_insert(0.) += cpu;
        }
        if let Some(ram) = ram {
            self.ram = Some(self.ram.unwrap_or_default().saturating_add(ram));
        }
    }

    fn resources(self) -> Resources {
        Resources { cpu_percent: self.cpu.map(|v| v.round().clamp(0., 100.) as u8), ram_mb: self.ram.map(|n| n.div_ceil(1_000_000)) }
    }
}

#[derive(Default)]
struct Reading {
    seen: HashSet<Identity>,
    total: Sum,
    syntra: Sum,
    agents: BTreeMap<ProviderKind, Sum>,
    processes: BTreeMap<Owner, Sum>,
    partial: bool,
}

impl Reading {
    fn finish(self) -> ProcessUsage {
        ProcessUsage {
            total: self.total.resources(),
            syntra: self.syntra.resources(),
            agents: self.agents.into_iter().map(|(provider, sum)| (provider, sum.resources())).collect(),
            processes: self.processes.into_iter().map(|((provider, connection), sum)| (provider, connection, sum.resources())).collect(),
            partial: self.partial,
        }
    }
}

impl Deltas {
    fn record(&mut self, reading: &mut Reading, now: Instant, capacity: Option<u32>, host: Option<ConnectionId>, owner: Option<Owner>, counters: Counters) {
        let id = Identity { host, pid: counters.pid, started: counters.started };
        if !reading.seen.insert(id) {
            return;
        }
        let cpu = self.previous.insert(id, (now, counters.cpu_ns)).and_then(|(at, old)| {
            let elapsed = now.checked_duration_since(at)?;
            if elapsed.is_zero() || elapsed > INTERVAL * 3 {
                return None;
            }
            Some(counters.cpu_ns.checked_sub(old)? as f64 * 100. / (elapsed.as_nanos() as f64 * f64::from(capacity?)))
        });
        reading.partial |= cpu.is_none() || counters.resident.is_none();
        let sum = match owner {
            Some(owner) => {
                reading.processes.entry(owner).or_default().add(cpu, counters.resident);
                reading.agents.entry(owner.0).or_default()
            }
            None => &mut reading.syntra,
        };
        sum.add(cpu, counters.resident);
        reading.total.add(cpu, counters.resident);
    }

    fn sample(&mut self, hosts: &Hosts) -> ProcessUsage {
        let mut reading = Reading::default();
        let now = Instant::now();
        let capacity = usage::processors();
        if let Some(app) = usage::current() {
            self.record(&mut reading, now, capacity, None, None, app);
        } else {
            reading.partial = true;
        }
        let deadline = now + Duration::from_millis(450);
        let pending: Vec<_> = sources(hosts)
            .into_iter()
            .map(|source| {
                let id = source.handle.request(Request::ProcessUsage);
                let answer = source.requests.expect(id);
                (source, id, answer)
            })
            .collect();
        for (source, id, answer) in pending {
            for &owner in source.owners.values() {
                reading.agents.entry(owner.0).or_default();
                reading.processes.entry(owner).or_default();
            }
            let response = answer.recv_deadline(deadline);
            if response.is_err() {
                source.handle.send(ToHost::Cancel { id });
            }
            let Ok(Ok(Reply::ProcessUsage(snapshot))) = response else {
                reading.partial = true;
                continue;
            };
            let generation = Some(source.generation);
            reading.partial |= snapshot.partial;
            if let Some(helper) = snapshot.helper {
                self.record(&mut reading, now, capacity, generation, None, helper);
            }
            let mut measured = HashSet::new();
            for (process, counters) in snapshot.members {
                if let Some(&owner) = source.owners.get(&process) {
                    self.record(&mut reading, now, capacity, generation, Some(owner), counters);
                    measured.insert(process);
                }
            }
            reading.partial |= measured.len() != source.owners.len();
        }
        self.previous.retain(|id, _| reading.seen.contains(id));
        reading.finish()
    }
}

#[cfg(test)]
mod tests;
