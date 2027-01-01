use super::*;
use std::collections::BTreeMap;
use syntra_providers::history::kimi::{
    agent_id,
    usage::{Fed, Ledger, Tail, TurnSpend},
};

pub(in crate::runtime) struct Cursor {
    home: TargetPath,
    session: NativeId,
    place: Option<(Roots, String)>,
    main: Tail,
    agents: BTreeMap<String, Agent>,
    ledger: Ledger,
}

const RECENT: u64 = 256 << 10;
const QUIET: u8 = 8;

#[derive(Default)]
struct Agent {
    tail: Tail,
    quiet: u8,
}

enum Reading {
    Steady,
    Lost,
}

fn piece(roots: &Roots, port: &dyn WorkPort, cancel: &Cancellation, relative: &str, offset: u64) -> Result<(Vec<u8>, u64)> {
    cancel.check()?;
    let file = roots.file(relative);
    let Reply::Bytes { bytes, total } = port.request(&file.target, Request::Read { path: file.path.to_string(), offset, limit: CHUNK }, cancel)? else { return Err(Error::InvalidData) };
    Ok((bytes.0, total))
}

fn end(roots: &Roots, port: &dyn WorkPort, cancel: &Cancellation, relative: &str, back: u64) -> Result<Tail> {
    let size = roots.verify(port, cancel, relative, false)?.size.saturating_sub(back);
    let start = size.saturating_sub(64);
    let (mut bytes, _) = if size == 0 { (Vec::new(), 0) } else { piece(roots, port, cancel, relative, start)? };
    bytes.truncate((size - start) as usize);
    Ok(Tail::end(start + bytes.len() as u64, &bytes))
}

fn advance(roots: &Roots, port: &dyn WorkPort, cancel: &Cancellation, relative: &str, tail: &mut Tail, mut each: impl FnMut(&[u8])) -> Result<Reading> {
    let size = roots.verify(port, cancel, relative, false)?.size;
    let mut state = Reading::Steady;
    if size < tail.offset() {
        *tail = end(roots, port, cancel, relative, 0)?;
        return Ok(Reading::Lost);
    }
    while tail.offset() < size {
        let before = tail.offset();
        let (bytes, _) = piece(roots, port, cancel, relative, tail.start())?;
        match tail.feed(&bytes, &mut each) {
            Fed::Rewritten => {
                *tail = end(roots, port, cancel, relative, 0)?;
                return Ok(Reading::Lost);
            }
            Fed::Read { skipped: true } => state = Reading::Lost,
            Fed::Read { skipped: false } => {}
        }
        if tail.offset() == before {
            break;
        }
    }
    Ok(state)
}

impl Cursor {
    pub(in crate::runtime) fn new(home: TargetPath, session: NativeId) -> Self {
        Self { home, session, place: None, main: Tail::default(), agents: BTreeMap::new(), ledger: Ledger::default() }
    }

    fn locate(&mut self, port: &dyn WorkPort, cancel: &Cancellation) -> Result<()> {
        if self.place.is_none() {
            let roots = Roots::new(self.home.clone(), ProviderKind::Kimi, port, cancel)?;
            let (mut files, _) = roots.session_files(port, cancel, &self.session)?;
            let relative = files.pop().filter(|_| files.is_empty()).ok_or(Error::InvalidData)?;
            let folder = folder(&relative).ok_or(Error::InvalidData)?.to_owned();
            self.place = Some((roots, folder));
        }
        Ok(())
    }

    fn names(roots: &Roots, port: &dyn WorkPort, cancel: &Cancellation, folder: &str) -> Result<Vec<String>> {
        let mut names = Vec::new();
        let mut after = None;
        while names.len() < AGENTS {
            cancel.check()?;
            let request = Request::List { path: roots.file(&format!("{folder}/agents")).path.to_string(), after: after.take(), limit: 256 };
            let Reply::Entries { entries, truncated } = port.request(&roots.root.target, request, cancel)? else { return Err(Error::InvalidData) };
            after = entries.last().map(|entry| entry.name.clone());
            names.extend(entries.into_iter().filter(|entry| entry.directory && agent_id(&entry.name)).map(|entry| entry.name));
            if !truncated || after.is_none() {
                break;
            }
        }
        Ok(names)
    }

    pub(in crate::runtime) fn skip_existing(&mut self, port: &dyn WorkPort, cancel: &Cancellation) -> Result<()> {
        self.locate(port, cancel)?;
        let Some((roots, folder)) = &self.place else { return Err(Error::InvalidData) };
        let main = end(roots, port, cancel, &format!("{folder}{WIRE}"), RECENT)?;
        let mut agents = BTreeMap::new();
        for name in Self::names(roots, port, cancel, folder)? {
            if let Some(tail) = optional(end(roots, port, cancel, &format!("{folder}/agents/{name}/wire.jsonl"), 0))? {
                agents.insert(name, Agent { tail, quiet: QUIET });
            }
        }
        (self.main, self.agents, self.ledger) = (main, agents, Ledger::default());
        Ok(())
    }

    pub(in crate::runtime) fn collect(&mut self, port: &dyn WorkPort, cancel: &Cancellation) -> Result<Vec<TurnSpend>> {
        if optional(self.locate(port, cancel))?.is_none() {
            return Ok(Vec::new());
        }
        let Some((roots, folder)) = &self.place else { return Ok(Vec::new()) };
        let ledger = &mut self.ledger;
        let read = advance(roots, port, cancel, &format!("{folder}{WIRE}"), &mut self.main, |line| ledger.main_line(line));
        if let Some(Reading::Lost) = optional(read)? {
            self.ledger.lose();
        }
        let Some((roots, folder)) = self.place.as_ref().filter(|_| self.ledger.finished()) else { return Ok(Vec::new()) };
        for name in optional(Self::names(roots, port, cancel, folder))?.unwrap_or_default() {
            let named = self.ledger.names(&name);
            let agent = self.agents.entry(name.clone()).or_default();
            if agent.quiet >= QUIET && !named {
                continue;
            }
            let before = agent.tail.offset();
            let ledger = &mut self.ledger;
            let read = advance(roots, port, cancel, &format!("{folder}/agents/{name}/wire.jsonl"), &mut agent.tail, |line| ledger.agent_line(line));
            agent.quiet = if agent.tail.offset() == before { agent.quiet.saturating_add(1) } else { 0 };
            if let Some(Reading::Lost) = optional(read)? {
                self.ledger.lose();
            }
        }
        Ok(self.ledger.take())
    }
}
