use super::*;
use crossbeam_channel::RecvTimeoutError;
use import::KimiUsage;
use std::sync::Mutex;
use syntra_core::event::TurnUsage;
use work::{Cancellation, Completed, Pool};

const WAITING: usize = 16;
const QUEUE: usize = 64;
const ATTEMPTS: usize = 8;
const PAUSE: Duration = Duration::from_millis(250);

type Found = Vec<(NativeId, TurnUsage)>;

#[derive(Clone, Debug)]
struct Turn {
    id: NativeId,
    number: u64,
}

struct Spent {
    first: u64,
    last: u64,
    usage: TurnUsage,
}

pub(super) struct Meter {
    usage: Option<KimiUsage>,
    waiting: VecDeque<Turn>,
    unclaimed: VecDeque<Spent>,
}

pub(super) struct Attached {
    connection: ConnectionId,
    external: NativeId,
    meter: Arc<Mutex<Meter>>,
}

enum Task {
    Skip,
    Collect { turn: Turn },
}

pub(super) struct Job {
    id: u64,
    meter: Arc<Mutex<Meter>>,
    task: Task,
    cancel: Cancellation,
    attempt: usize,
    found: Found,
}

fn assign(waiting: &mut VecDeque<Turn>, unclaimed: &mut VecDeque<Spent>) -> Found {
    let mut found = Found::new();
    waiting.retain(|turn| {
        let Some(spent) = unclaimed.iter().position(|spent| (spent.first..=spent.last).contains(&turn.number)).and_then(|index| unclaimed.remove(index)) else {
            return unclaimed.iter().all(|spent| spent.last < turn.number);
        };
        found.push((turn.id.clone(), spent.usage));
        false
    });
    let excess = unclaimed.len().saturating_sub(WAITING);
    unclaimed.drain(..excess);
    found
}

impl Meter {
    fn run(&mut self, job: &mut Job, port: &dyn WorkPort) -> bool {
        let Some(usage) = &mut self.usage else { return true };
        match &job.task {
            Task::Skip => {
                if usage.skip_existing(port, &job.cancel).is_err() {
                    self.usage = None;
                }
                true
            }
            Task::Collect { turn } => {
                if job.attempt == 0 {
                    if self.waiting.len() == WAITING {
                        self.waiting.pop_front();
                    }
                    self.waiting.push_back(turn.clone());
                }
                job.found.extend(assign(&mut self.waiting, &mut self.unclaimed));
                if self.waiting.iter().any(|other| other.id == turn.id) {
                    let Ok(spent) = usage.collect(port, &job.cancel) else { return true };
                    self.unclaimed.extend(spent.into_iter().filter_map(|turn| Some(Spent { first: turn.first_turn?, last: turn.last_turn?, usage: turn.usage })));
                    job.found.extend(assign(&mut self.waiting, &mut self.unclaimed));
                }
                !self.waiting.iter().any(|other| other.id == turn.id)
            }
        }
    }
}

impl Job {
    fn run(&mut self, port: &dyn WorkPort) -> bool {
        let meter = self.meter.clone();
        let done = meter.lock().map_or(true, |mut meter| meter.run(self, port));
        self.attempt += 1;
        done || self.attempt == ATTEMPTS || self.cancel.check().is_err()
    }
}

fn serve(jobs: &Receiver<Job>, results: &Sender<Completed>, port: &dyn WorkPort) {
    let mut later = VecDeque::<(Instant, Job)>::new();
    loop {
        let next = match later.front() {
            None => jobs.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some((due, _)) => jobs.recv_deadline(*due),
        };
        let mut job = match next {
            Ok(job) => job,
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => match later.pop_front() {
                Some((_, job)) => job,
                None => continue,
            },
        };
        if !job.run(port) && later.len() < QUEUE {
            later.push_back((Instant::now() + PAUSE, job));
        } else if results.send(Completed::spent(job.id, job.found)).is_err() {
            return;
        }
    }
}

impl Pool {
    fn spend(&mut self, port: &Arc<dyn WorkPort>, target: &Target, session: SessionId, meter: Arc<Mutex<Meter>>, task: Task) -> Result<()> {
        if !self.spending.contains_key(target) {
            let (sender, jobs) = bounded::<Job>(QUEUE);
            let (results, port) = (self.sender.clone(), port.clone());
            thread::Builder::new().name("chat-usage".into()).spawn(move || serve(&jobs, &results, port.as_ref()))?;
            self.spending.insert(target.clone(), sender);
        }
        let cancel = Cancellation::default();
        let id = self.track_spend(session, &cancel);
        let job = Job { id, meter, task, cancel, attempt: 0, found: Vec::new() };
        if !self.spending.get(target).is_some_and(|sender| sender.try_send(job).is_ok()) {
            self.forget_spend(id);
            return Err(Error::Busy);
        }
        Ok(())
    }
}

impl Engine {
    pub(super) fn meter(&mut self, connection: ConnectionId, id: SessionId, external: &NativeId, fresh: bool) {
        let Some(slot) = self.sessions.get_mut(&id).filter(|slot| slot.meta.provider.usage_in_history()) else { return };
        if slot.meter.as_ref().is_some_and(|known| known.connection == connection && known.external == *external) {
            return;
        }
        slot.meter = None;
        let target = slot.meta.root.target.clone();
        let Some(home) = self.facts.get(&target).map(|facts| TargetPath { target: target.clone(), path: facts.home.as_str().into() }) else { return };
        let meter = Arc::new(Mutex::new(Meter { usage: Some(KimiUsage::new(home, external.clone())), waiting: VecDeque::new(), unclaimed: VecDeque::new() }));
        if fresh || self.pool.spend(&self.ports.work, &target, id, meter.clone(), Task::Skip).is_ok() {
            slot.meter = Some(Attached { connection, external: external.clone(), meter });
        }
    }

    pub(super) fn measure(&mut self, connection: ConnectionId, session: SessionId, id: NativeId, number: u64) {
        let Some(slot) = self.sessions.get(&session) else { return };
        let Some(meter) = slot.meter.as_ref().filter(|known| known.connection == connection).map(|known| known.meter.clone()) else { return };
        let _ = self.pool.spend(&self.ports.work, &slot.meta.root.target, session, meter, Task::Collect { turn: Turn { id, number } });
    }

    pub(super) fn spent(&mut self, id: SessionId, turns: Found) {
        let Some(slot) = self.sessions.get_mut(&id) else { return };
        for (turn, usage) in turns {
            slot.state.late_usage(&turn, usage);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(id: &str, number: u64) -> Turn {
        Turn { id: id.into(), number }
    }

    fn spent(first: u64, last: u64, total: u64) -> Spent {
        Spent { first, last, usage: TurnUsage { total: Some(total), ..Default::default() } }
    }

    fn totals(found: Found) -> Vec<(String, u64)> {
        found.into_iter().map(|(turn, usage)| (turn.as_str().to_owned(), usage.total.unwrap())).collect()
    }

    #[test]
    fn usage_follows_the_turn_number_written_by_the_cli() {
        let run = |turns: &[(&str, u64)], read: &[(u64, u64, u64)]| {
            let mut waiting = turns.iter().map(|(id, number)| turn(id, *number)).collect();
            let found = assign(&mut waiting, &mut read.iter().map(|(first, last, total)| spent(*first, *last, *total)).collect());
            (totals(found), waiting.len())
        };
        assert_eq!(run(&[("a", 3)], &[]), (vec![], 1));
        assert_eq!(run(&[("a", 3)], &[(3, 3, 5)]), (vec![("a".into(), 5)], 0));
        assert_eq!(run(&[("a", 3), ("b", 4)], &[(3, 3, 5), (4, 4, 6)]), (vec![("a".into(), 5), ("b".into(), 6)], 0));
        assert_eq!(run(&[("a", 3), ("b", 4)], &[(3, 3, 5)]), (vec![("a".into(), 5)], 1));
        assert_eq!(run(&[("a", 3), ("b", 4)], &[(4, 4, 6)]), (vec![("b".into(), 6)], 0));
        assert_eq!(run(&[("steered", 6)], &[(1, 2, 9), (5, 7, 4)]), (vec![("steered".into(), 4)], 0));
        assert_eq!(run(&[("a", 3)], &[(1, 2, 9)]), (vec![], 1));
    }

    #[test]
    fn usage_read_before_its_turn_is_announced_is_kept_once_and_bounded() {
        let (mut waiting, mut unclaimed) = (VecDeque::from([turn("a", 3)]), VecDeque::from([spent(3, 3, 5), spent(4, 4, 6)]));
        assert_eq!(totals(assign(&mut waiting, &mut unclaimed)), [("a".to_owned(), 5)]);
        waiting.push_back(turn("b", 4));
        assert_eq!(totals(assign(&mut waiting, &mut unclaimed)), [("b".to_owned(), 6)]);
        assert!(waiting.is_empty() && unclaimed.is_empty());
        unclaimed.extend((10..100).map(|number| spent(number, number, 1)));
        assert!(assign(&mut waiting, &mut unclaimed).is_empty());
        assert_eq!((unclaimed.len(), unclaimed.back().map(|spent| spent.last)), (WAITING, Some(99)));
    }
}
