use super::*;

const ANCHOR: usize = 64;
const PENDING: usize = 4096;
const SEEN: usize = 16384;

#[derive(Clone, Debug, PartialEq)]
pub struct TurnSpend {
    pub usage: TurnUsage,
    pub model: Option<String>,
    pub first_turn: Option<u64>,
    pub last_turn: Option<u64>,
    pub ended_ms: i64,
}

#[derive(Debug, Default)]
pub struct Tail {
    offset: u64,
    anchor: Vec<u8>,
    line: Vec<u8>,
    skipping: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Fed {
    Read { skipped: bool },
    Rewritten,
}

impl Tail {
    pub fn end(size: u64, last: &[u8]) -> Self {
        let whole = size == 0 || last.ends_with(b"\n");
        Self { offset: size, anchor: last[last.len().saturating_sub(ANCHOR)..].to_vec(), line: Vec::new(), skipping: !whole }
    }

    pub fn start(&self) -> u64 {
        self.offset - self.anchor.len() as u64
    }

    pub fn offset(&self) -> u64 {
        self.offset
    }

    pub fn feed(&mut self, bytes: &[u8], mut each: impl FnMut(&[u8])) -> Fed {
        let Some(fresh) = bytes.strip_prefix(self.anchor.as_slice()) else { return Fed::Rewritten };
        let mut skipped = false;
        for part in fresh.split_inclusive(|byte| *byte == b'\n') {
            let ended = part.ends_with(b"\n");
            if !self.skipping && self.line.len() + part.len() > LINE_LIMIT {
                self.line = Vec::new();
                self.skipping = true;
                skipped = true;
            }
            if !self.skipping {
                self.line.extend_from_slice(part);
                if ended {
                    each(&self.line);
                    self.line.clear();
                }
            }
            self.skipping &= !ended;
        }
        self.offset += fresh.len() as u64;
        self.anchor = bytes[bytes.len().saturating_sub(ANCHOR)..].to_vec();
        Fed::Read { skipped }
    }
}

#[derive(Default)]
struct Run {
    prompted: bool,
    steps: bool,
    main: Spend,
    agents: Spend,
    lost: bool,
    model: Option<String>,
    mixed: bool,
    first: Option<u64>,
    last: Option<u64>,
    ended_ms: i64,
    paused: bool,
}

impl Run {
    fn finish(self) -> Option<TurnSpend> {
        let main = self.main.sum();
        let agents = self.agents.sum();
        let partial = self.lost || !self.prompted || self.main.missing || self.agents.missing;
        let total = match (main, agents) {
            (Some(main), Some(agents)) => main.add(agents),
            (main, agents) => main.or(agents)?,
        };
        let mut usage = Tokens { partial: partial || total.partial, ..total }.usage(UsageSource::ModelTotals);
        usage.main_agent_tokens = Some(main.map_or(0, Tokens::total));
        Some(TurnSpend { usage, model: self.model.filter(|_| !self.mixed), first_turn: self.first, last_turn: self.last, ended_ms: self.ended_ms })
    }
}

#[derive(Default)]
pub struct Ledger {
    open: Run,
    closed: Vec<Run>,
    agents: Vec<(i64, Spend)>,
    seen: HashSet<String>,
    floor_ms: i64,
    named: HashSet<String>,
}

impl Ledger {
    pub fn lose(&mut self) {
        self.open.lost = true;
    }

    pub fn names(&self, agent: &str) -> bool {
        self.named.contains(agent)
    }

    pub fn finished(&self) -> bool {
        !self.closed.is_empty()
    }

    fn fresh(&mut self, event: &Value) -> bool {
        if self.seen.len() >= SEEN {
            self.seen.clear();
        }
        field(event, "uuid").is_none_or(|id| self.seen.insert(short(id, 256)))
    }

    pub fn main_line(&mut self, line: &[u8]) {
        if line.trim_ascii().is_empty() {
            return;
        }
        let Some((text, v)) = std::str::from_utf8(line).ok().and_then(|text| Some((text, serde_json::from_str::<Value>(text).ok()?))) else {
            self.lose();
            return;
        };
        for (at, _) in text.match_indices("agent-") {
            let name = &text[at..at + 6 + text[at + 6..].bytes().take_while(u8::is_ascii_digit).count()];
            if self.named.len() < PENDING && agent_id(name) {
                self.named.insert(name.to_owned());
            }
        }
        let at = millis(&v, "time").unwrap_or_default();
        let event = &v["event"];
        match (field(&v, "type"), field(event, "type")) {
            (Some("forked"), _) => {
                *self = Self { floor_ms: at, ..Self::default() };
            }
            (Some("turn.prompt"), _) => {
                if self.open.steps && !self.open.paused {
                    self.open = Run::default();
                }
                self.open.paused = false;
                self.open.prompted |= !self.open.steps;
                self.open.first = self.open.first.or(v["turnId"].as_u64());
            }
            (Some("usage.record"), _) if v["usageScope"] == "turn" => {
                if let Some(model) = owned(&v, "model").filter(|model| !crate::credential(model)) {
                    self.open.mixed |= self.open.model.as_ref().is_some_and(|known| *known != model);
                    self.open.model = Some(model);
                }
            }
            (Some("context.append_loop_event"), Some("step.begin")) => self.open.steps = true,
            (Some("context.append_loop_event"), Some("step.end")) if self.fresh(event) => {
                self.open.steps = true;
                self.open.main.step(&event["usage"]);
            }
            (Some("turn.ended"), _) => {
                self.open.last = v["turnId"].as_u64();
                self.open.first = self.open.first.or(self.open.last);
                self.open.ended_ms = at;
                self.open.paused = true;
                if v["continuation"] != "turn" {
                    self.closed.push(std::mem::take(&mut self.open));
                }
            }
            _ => {}
        }
    }

    pub fn agent_line(&mut self, line: &[u8]) {
        let Ok(v) = serde_json::from_slice::<Value>(line) else {
            return;
        };
        let (at, event) = (millis(&v, "time").unwrap_or_default(), &v["event"]);
        if v["type"] != "context.append_loop_event" || event["type"] != "step.end" || at <= self.floor_ms && self.floor_ms > 0 || !self.fresh(event) {
            return;
        }
        let mut spend = Spend::default();
        spend.step(&event["usage"]);
        let full = self.agents.len() >= PENDING;
        match self.agents.last_mut().filter(|_| full) {
            Some((last, sum)) => {
                *last = at.max(*last);
                sum.missing |= spend.missing;
                if let Some(tokens) = spend.tokens {
                    sum.add(tokens);
                }
            }
            None => self.agents.push((at, spend)),
        }
    }

    pub fn take(&mut self) -> Vec<TurnSpend> {
        let mut closed = std::mem::take(&mut self.closed);
        self.named.clear();
        self.agents.retain(|(at, spend)| {
            let Some(run) = closed.iter_mut().find(|run| run.ended_ms >= *at) else { return true };
            run.agents.missing |= spend.missing;
            if let Some(tokens) = spend.tokens {
                run.agents.add(tokens);
            }
            false
        });
        closed.into_iter().filter_map(Run::finish).collect()
    }
}
