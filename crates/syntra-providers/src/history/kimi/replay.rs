use super::*;
use std::collections::HashMap;
use syntra_core::{
    command::ProviderSettings,
    event::{ApprovalChoice, ApprovalOption, ApprovalSubject, Invocation, TurnOrigin, TurnOutcome},
    ids::{ApprovalId, ConnectionId},
};

struct Segment {
    branch: String,
    base: Option<(String, u64)>,
    first: u64,
    last: u64,
}

fn branches(entries: &[Entry], warnings: &mut u32) -> (Vec<(u64, u64)>, HashSet<u64>) {
    let mut paired = HashSet::new();
    let mut segments: Vec<Segment> = Vec::new();
    let mut open = Segment { branch: "main".into(), base: None, first: 1, last: u64::MAX };
    for entry in entries {
        if let Item::Switch { branch, base, line, paired: undo } = &entry.item {
            paired.extend(undo);
            let next = Segment { branch: branch.clone(), base: Some((base.clone(), *line)), first: entry.line + 1, last: u64::MAX };
            segments.push(Segment { last: entry.line - 1, ..std::mem::replace(&mut open, next) });
        }
    }
    let mut ranges = Vec::new();
    let mut edge = open.base.clone();
    ranges.push((open.first, open.last));
    let mut left = segments.len();
    while let Some((branch, line)) = edge.take() {
        let Some(index) = segments[..left].iter().rposition(|segment| segment.branch == branch) else {
            *warnings = warnings.saturating_add(1);
            break;
        };
        let segment = &segments[index];
        ranges.push((segment.first, segment.last.min(line)));
        edge.clone_from(&segment.base);
        left = index;
    }
    ranges.reverse();
    (ranges, paired)
}

fn owned_from(live: &[Entry], anchor: usize, id: Option<&str>) -> usize {
    let Some(id) = id else { return anchor };
    let (mut start, mut injected) = (anchor, false);
    for index in (0..anchor).rev() {
        match &live[index].item {
            Item::Message(Message { id: Some(own), .. }) | Item::Hidden(own) if own == id => {
                if injected {
                    break;
                }
                start = index;
            }
            Item::Injection(owner) if owner == id => {
                injected = true;
                start = index;
            }
            Item::Message(_) | Item::Hidden(_) | Item::Injection(_) | Item::Reply { .. } => break,
            _ => {}
        }
    }
    start
}

fn active(entries: Vec<Entry>, warnings: &mut u32) -> Vec<Entry> {
    let (ranges, paired) = branches(&entries, warnings);
    let mut ranges = ranges.into_iter().peekable();
    let mut live: Vec<Entry> = Vec::with_capacity(entries.len());
    let mut anchors: Vec<usize> = Vec::new();
    for entry in entries {
        while ranges.next_if(|(_, last)| *last < entry.line).is_some() {}
        if ranges.peek().is_none_or(|(first, _)| entry.line < *first) {
            continue;
        }
        match &entry.item {
            Item::Switch { .. } => continue,
            Item::Undo(count) => {
                if !paired.contains(&entry.line) && (1..=anchors.len()).contains(count) {
                    let anchor = anchors[anchors.len() - count];
                    let id = match &live[anchor].item {
                        Item::Prompt { id, .. } => id.as_deref(),
                        _ => None,
                    };
                    live.truncate(owned_from(&live, anchor, id));
                    anchors.truncate(anchors.len() - count);
                }
                continue;
            }
            Item::Clear | Item::Compaction { .. } => anchors.clear(),
            Item::Prompt { counts: true, .. } => anchors.push(live.len()),
            _ => {}
        }
        live.push(entry);
    }
    live
}

fn merge(live: &mut [Entry]) -> HashSet<String> {
    let mut texts: HashMap<(String, u64), usize> = HashMap::new();
    let mut steps: HashMap<u64, String> = HashMap::new();
    let mut ended: HashSet<String> = HashSet::new();
    let mut dropped = HashSet::new();
    for index in 0..live.len() {
        match &mut live[index].item {
            Item::Prompt { steer: false, .. } => steps.clear(),
            Item::Step { id, number: Some(number) } => {
                if let Some(previous) = steps.insert(*number, id.clone()).filter(|previous| previous != id && !ended.contains(previous)) {
                    dropped.insert(previous);
                }
            }
            Item::StepEnd { id, reason, .. } if !matches!(reason.as_str(), "error" | "interrupted" | "cancelled") => {
                ended.insert(id.clone());
            }
            Item::Text { step, block, text } => {
                let key = (step.clone(), *block);
                if let Some(&first) = texts.get(&key) {
                    let more = std::mem::take(text);
                    if let Item::Text { text, .. } = &mut live[first].item {
                        text.push_str(&more);
                    }
                } else {
                    texts.insert(key, index);
                }
            }
            _ => {}
        }
    }
    dropped
}

struct Turn {
    key: NativeId,
    message: Option<NativeId>,
    prompt: Option<String>,
    started: bool,
    cancelled: bool,
    planned: bool,
    last: String,
    spend: Spend,
    model: Option<String>,
}

struct Running {
    key: NativeId,
    name: String,
    record: Option<usize>,
    command: bool,
    background: bool,
    changes: Vec<syntra_core::event::FileChange>,
    questions: Vec<syntra_core::event::Question>,
}

struct Replay<'a> {
    parser: &'a mut Parser,
    agent: bool,
    forked: u64,
    turn: Option<Turn>,
    messages: HashMap<String, NativeId>,
    calls: HashMap<String, Running>,
    ids: HashMap<String, String>,
    denied: HashSet<String>,
    settings: ProviderSettings,
    applied: Option<ProviderSettings>,
    serial: u32,
}

impl Parser {
    pub(in crate::history) fn finish_kimi(&mut self) -> Result<(), Issue> {
        if self.kimi.newer {
            return Err(Issue::Newer);
        }
        self.identify()?;
        let entries = std::mem::take(&mut self.kimi.entries);
        let forked = entries.iter().rev().find(|entry| matches!(entry.item, Item::Forked)).map_or(0, |entry| entry.line);
        let mut live = active(entries, &mut self.warnings);
        let dropped = merge(&mut live);
        let agent = self.preview.source.session.as_str().contains('/');
        let mut replay = Replay { parser: self, agent, forked, turn: None, messages: HashMap::new(), calls: HashMap::new(), ids: HashMap::new(), denied: HashSet::new(), settings: ProviderSettings::default(), applied: None, serial: 0 };
        let mut at = 0;
        for entry in live {
            at = entry.at;
            replay.entry(entry, &dropped)?;
        }
        replay.close(at);
        for spawn in &mut self.kimi.extras.spawns {
            if spawn.status == WorkerStatus::Running {
                spawn.status = WorkerStatus::Lost;
            }
        }
        Ok(())
    }
}

impl Replay<'_> {
    fn mark(&mut self, at_ms: i64, action: Action) {
        if !self.agent {
            let before = self.parser.records.len();
            self.parser.kimi.extras.marks.push(Mark { before, at_ms, action });
        }
    }

    fn event(&mut self, at: i64, event: AgentEvent) {
        self.mark(at, Action::Event(event));
    }

    fn start(&mut self, at: i64) {
        let Some(turn) = self.turn.as_mut().filter(|turn| !turn.started) else { return };
        turn.started = true;
        let message = turn.message.clone().or_else(|| self.messages.get(turn.prompt.as_deref()?).cloned());
        let origin = message.map_or(TurnOrigin::Unknown, |message| TurnOrigin::User { message });
        let key = turn.key.clone();
        if self.applied.as_ref() != Some(&self.settings) {
            self.applied = Some(self.settings.clone());
            self.event(at, AgentEvent::SettingsApplied(self.settings.clone()));
        }
        self.event(at, AgentEvent::TurnStarted { turn: key, origin });
    }

    fn model(&mut self, at: i64, model: String) {
        if crate::credential(&model) {
            return;
        }
        self.parser.preview.model = Some(short(&model, 128));
        self.settings.model = Some(model.clone());
        if let Some(turn) = self.turn.as_mut().filter(|turn| turn.started && turn.model.as_ref() != Some(&model)) {
            turn.model = Some(model.clone());
            self.event(at, AgentEvent::EffectiveModel(model));
        }
    }

    fn end(&mut self, at: i64, outcome: TurnOutcome) {
        if self.turn.as_ref().is_some_and(|turn| turn.message.is_some()) || matches!(outcome, TurnOutcome::Failed { .. }) {
            self.start(at);
        }
        let Some(turn) = self.turn.take().filter(|turn| turn.started) else { return };
        if let Some(tokens) = turn.spend.sum() {
            self.event(at, AgentEvent::TurnUsage { turn: turn.key.clone(), usage: tokens.usage(UsageSource::MainAgent) });
        }
        self.event(at, AgentEvent::TurnEnded { turn: turn.key, outcome });
    }

    fn close(&mut self, at: i64) {
        let Some(turn) = &self.turn else { return };
        let outcome = match turn.last.as_str() {
            _ if turn.cancelled => TurnOutcome::Interrupted,
            "end_turn" => TurnOutcome::Completed,
            _ => TurnOutcome::Unknown,
        };
        self.end(at, outcome);
    }

    fn write(&mut self, at: i64, record: Record) -> Result<(), Issue> {
        if matches!(record, Record::User { .. } | Record::Assistant { .. }) {
            *self.parser.preview.count.get_or_insert(0) += 1;
        }
        self.parser.push(at, record)
    }

    fn images(&mut self, at: i64, key: &NativeId, images: Vec<ImageSource>, operation: Option<&NativeId>) -> Result<(), Issue> {
        for (index, image) in images.into_iter().enumerate() {
            self.write(at, Record::Image { key: format!("{}/image/{index}", key.as_str()).into(), image, alt: String::new(), operation: operation.cloned() })?;
        }
        Ok(())
    }

    fn message(&mut self, at: i64, line: u64, message: Message) -> Result<(), Issue> {
        let key = match &message.id {
            Some(id) if self.messages.contains_key(id) => return Ok(()),
            Some(id) => format!("archive/user/{id}"),
            None if self.parser.kimi.asked => format!("archive/user/line-{line}"),
            None => format!("archive/text/{}", self.parser.records.len()),
        };
        let key = NativeId::from(key);
        if let Some(id) = message.id {
            self.messages.insert(id, key.clone());
        }
        if self.parser.preview.title.is_empty() {
            self.parser.preview.title = redaction::title(&message.text).unwrap_or_default();
        }
        self.write(at, Record::User { key: key.clone(), text: message.text.into(), attachments: message.files })?;
        self.images(at, &key, message.images, None)?;
        if let Some(turn) = self.turn.as_mut().filter(|turn| !turn.started) {
            turn.message = Some(key);
            self.start(at);
        }
        Ok(())
    }

    fn call(&mut self, at: i64, call: Call) -> Result<(), Issue> {
        self.start(at);
        let key = NativeId::from(format!("archive/tool/{}", call.key));
        if let Some(id) = &call.id {
            self.ids.insert(id.clone(), call.key.clone());
        }
        if let Some(text) = call.plan {
            self.event(at, AgentEvent::PlanProposed { key: format!("archive/plan/{}", call.key).into(), text: text.into() });
        }
        let command = call.kind == OperationKind::Command;
        let quiet = tools::quiet(&call.name);
        let record = (!quiet).then_some(self.parser.records.len());
        if !quiet {
            let folder = &self.parser.kimi.folder;
            let operation = Operation {
                kind: call.kind,
                invocation: command.then_some(Invocation::CommandLine),
                title: call.title,
                input: call.input.map(Into::into),
                cwd: call.cwd.or_else(|| (!folder.is_empty()).then(|| folder.clone())),
                paths: call.paths,
                background: call.background,
            };
            self.write(at, Record::Tool { key: key.clone(), operation })?;
        }
        self.calls.insert(call.key, Running { key, name: call.name, record, command, background: call.background, changes: call.changes, questions: call.questions });
        Ok(())
    }

    fn outcome(&mut self, at: i64, outcome: Outcome) -> Result<(), Issue> {
        let known = outcome.parent.as_ref().filter(|key| self.calls.contains_key(*key)).or_else(|| self.ids.get(outcome.id.as_ref()?));
        let Some(call) = known.cloned().and_then(|key| self.calls.remove(&key)) else {
            self.parser.note_problem();
            return Ok(());
        };
        let denied = outcome.id.as_ref().is_some_and(|id| self.denied.remove(id));
        if call.record.is_none() {
            return self.asked(at, call, outcome);
        }
        let stopped = self.turn.as_ref().is_some_and(|turn| turn.cancelled) && !call.background;
        let status = match outcome.failed {
            true if denied => OperationStatus::Denied,
            true if stopped => OperationStatus::Cancelled,
            _ if outcome.output.contains("\nstop_reason: cancelled\n") => OperationStatus::Cancelled,
            true => OperationStatus::Failed,
            false => OperationStatus::Succeeded,
        };
        let done = status == OperationStatus::Succeeded;
        let exit_code = if call.command { tools::exit_code(&outcome.output).or((done && !call.background).then_some(0)) } else { None };
        let result = OperationResult { status, exit_code, output: (!outcome.output.is_empty()).then(|| outcome.output.into()), changes: if done { call.changes } else { Vec::new() }, streams: None, duration_ms: outcome.duration_ms, error: None };
        self.write(at, Record::Result { key: call.key.clone(), result })?;
        self.images(at, &call.key, outcome.images, Some(&call.key))
    }

    fn asked(&mut self, at: i64, call: Running, outcome: Outcome) -> Result<(), Issue> {
        if call.name != "AskUserQuestion" || call.questions.is_empty() || outcome.failed && outcome.answers.is_none() && self.turn.is_none() {
            return Ok(());
        }
        let reply = match outcome.answers.filter(|_| !outcome.failed) {
            Some(given) => message::answers(&call.questions, &given, &mut self.parser.warnings).map_or(Reply::Dismissed, Reply::Answered),
            None => Reply::Withdrawn,
        };
        self.serial += 1;
        let option = |id: &str, kind| ApprovalOption { id: id.into(), kind, detail: None };
        let request = ApprovalRequest {
            id: ApprovalId { connection: ConnectionId(0), serial: self.serial },
            operation: Some(call.key),
            blocking: true,
            subject: ApprovalSubject::Questions(call.questions),
            reason: None,
            options: vec![option("accept", ApprovalChoice::Answer), option("decline", ApprovalChoice::Deny)],
        };
        self.mark(at, Action::Question { request, reply });
        Ok(())
    }

    fn prompt(&mut self, at: i64, line: u64, id: Option<String>, number: Option<u64>) {
        self.close(at);
        let name = match (&id, number) {
            (Some(id), _) => id.clone(),
            (None, Some(number)) => format!("{number}-{line}"),
            (None, None) => format!("line-{line}"),
        };
        let name = if self.parser.seen.insert(format!("turn/{name}")) { name } else { format!("{name}-{line}") };
        let message = id.as_ref().and_then(|id| self.messages.get(id)).cloned();
        let latest = matches!(self.parser.records.last(), Some((_, Record::User { key, .. })) if Some(key) == message.as_ref());
        self.turn = Some(Turn { key: format!("archive/turn/{name}").into(), message: message.filter(|_| latest), prompt: id, started: false, cancelled: false, planned: false, last: String::new(), spend: Spend::default(), model: None });
    }

    fn ended(&mut self, at: i64, reason: &str, message: &str, code: &str) -> Result<(), Issue> {
        let failed = matches!(reason, "failed" | "blocked") && !(message.is_empty() && code.is_empty() && reason == "blocked");
        let text = failed.then(|| crate::acp::kimi::errors::explain(&serde_json::json!({"code": -32603, "message": message, "data": {"code": code}}), true).text);
        if self.agent {
            self.turn = None;
            return text.map_or(Ok(()), |text| self.write(at, Record::Notice(text)));
        }
        let outcome = match text {
            Some(message) => TurnOutcome::Failed { message },
            None if matches!(reason, "cancelled" | "interrupted") => TurnOutcome::Interrupted,
            None => TurnOutcome::Completed,
        };
        self.end(at, outcome);
        Ok(())
    }

    fn running(&mut self, id: &str) -> Option<&mut Running> {
        self.calls.get_mut(self.ids.get(id)?)
    }

    fn entry(&mut self, entry: Entry, dropped: &HashSet<String>) -> Result<(), Issue> {
        let Entry { line, at, item } = entry;
        match item {
            Item::Prompt { steer: true, .. } | Item::Injection(_) | Item::Hidden(_) | Item::Undo(_) | Item::Switch { .. } | Item::Forked => {}
            Item::Prompt { id, turn, .. } => self.prompt(at, line, id, turn),
            Item::Message(message) => self.message(at, line, message)?,
            Item::Reply { id, text } => {
                self.start(at);
                let key = match id {
                    Some(id) => format!("archive/assistant/{id}"),
                    None if self.parser.kimi.answered => format!("archive/assistant/line-{line}"),
                    None => format!("archive/text/{}", self.parser.records.len()),
                };
                let text = visible(&text, &mut self.parser.warnings);
                self.write(at, Record::Assistant { key: key.into(), text })?;
            }
            Item::Step { .. } => self.start(at),
            Item::Text { step, block, text } => {
                if !dropped.contains(&step) && !text.trim().is_empty() {
                    self.start(at);
                    let text = visible(&text, &mut self.parser.warnings);
                    self.write(at, Record::Assistant { key: format!("archive/text/{step}/{block}").into(), text })?;
                }
            }
            Item::StepEnd { reason, model, spend, .. } => {
                if self.settings.model.is_none() {
                    if let Some(model) = model {
                        self.model(at, model);
                    }
                }
                let counted = line > self.forked;
                if let Some(turn) = &mut self.turn {
                    turn.last = reason;
                    if counted {
                        match spend.tokens {
                            Some(tokens) => turn.spend.add(tokens),
                            None => turn.spend.missing = true,
                        }
                    }
                }
            }
            Item::Call(call) => self.call(at, *call)?,
            Item::Result(outcome) => self.outcome(at, *outcome)?,
            Item::Alias(model) => self.model(at, model),
            Item::Effort(effort) => self.settings.effort = Some(effort),
            Item::TurnEnd { reason, message, code } => self.ended(at, &reason, &message, &code)?,
            Item::Cancel => {
                if let Some(turn) = &mut self.turn {
                    turn.cancelled = true;
                }
            }
            Item::Denied(call) => {
                self.denied.insert(call);
            }
            Item::Background(call) => {
                let record = self.running(&call).and_then(|call| {
                    call.background = true;
                    call.record
                });
                if let Some((_, Record::Tool { operation, .. })) = record.and_then(|index| self.parser.records.get_mut(index)) {
                    operation.background = true;
                }
            }
            Item::Todo(steps) => {
                let Some(turn) = self.turn.as_mut().filter(|turn| turn.started && (turn.planned || !steps.is_empty())) else { return Ok(()) };
                turn.planned = true;
                let key = turn.key.clone();
                self.event(at, AgentEvent::Plan { key, steps });
            }
            Item::Compaction { automatic } => self.event(at, AgentEvent::HistoryBoundary { compacted: true, automatic }),
            Item::Clear => self.write(at, Record::Notice(phrase!("The context was cleared here. Kimi does not remember the messages above.", "Здесь контекст был очищен. Kimi не помнит сообщения выше.").into()))?,
            Item::Spawned { agent, parent, call, title, role } => {
                let operation = call.as_deref().and_then(|call| self.running(call)).map(|call| call.key.clone());
                let spawns = &mut self.parser.kimi.extras.spawns;
                if !spawns.iter().any(|spawn| spawn.agent == agent) {
                    spawns.push(Spawn { agent, parent, operation, title, role, status: WorkerStatus::Running, started_ms: at, ended_ms: None, summary: None });
                }
            }
            Item::AgentEnd { agent, status, summary } => {
                if let Some(spawn) = self.parser.kimi.extras.spawns.iter_mut().find(|spawn| spawn.agent == agent) {
                    (spawn.status, spawn.ended_ms) = (status, Some(at));
                    if summary.is_some() {
                        spawn.summary = summary;
                    }
                }
            }
        }
        Ok(())
    }
}
