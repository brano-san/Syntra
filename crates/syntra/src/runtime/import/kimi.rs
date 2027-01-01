use super::*;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use syntra_core::{
    history::{ComparisonIssue as Problem, Difference},
    phrase,
};
use syntra_providers::history::kimi::{self, Action, Mark, Media, Reply as Answer, Spawn, State};

#[cfg(test)]
mod tests;
pub(in crate::runtime) mod usage;

const WIRE: &str = "/agents/main/wire.jsonl";
const IMAGE: u64 = 8 << 20;
const IMAGES: u64 = 16 << 20;
const AGENTS: usize = 500;
pub(super) const NOTE: &str = phrase!("Local copy · New messages start a clean thread unless you choose to continue the Kimi session.", "Локальная копия · Новые сообщения начнут чистую ветку, если не продолжить сессию Kimi.");
const MISSING_IMAGE: &str = phrase!("[Image unavailable]", "[Изображение недоступно]");

pub(in crate::runtime) struct Loaded {
    pub preview: Preview,
    pub records: Vec<(i64, Record)>,
    pub warnings: u32,
    pub agents: Vec<Archive>,
    marks: Vec<Mark>,
    workers: HashMap<NativeId, Spawn>,
}

impl From<Archive> for Loaded {
    fn from(Archive { preview, records, warnings, agents }: Archive) -> Self {
        Self { preview, records, warnings, agents, marks: Vec::new(), workers: HashMap::new() }
    }
}

fn folder(relative: &str) -> Option<&str> {
    relative.strip_suffix(WIRE)
}

fn agent_key(root: &NativeId, agent: &str) -> NativeId {
    format!("{}/{agent}", root.as_str()).into()
}

fn optional<T>(found: Result<T>) -> Result<Option<T>> {
    match found {
        Ok(found) => Ok(Some(found)),
        Err(error) if interrupted(&error) => Err(error),
        Err(_) => Ok(None),
    }
}

impl Roots {
    pub(super) fn kimi_base(home: &TargetPath, port: &dyn WorkPort, cancel: &Cancellation) -> Result<Option<String>> {
        if home.target.is_local() {
            return Ok(None);
        }
        match port.request(&home.target, Request::ProviderHome { provider: ProviderKind::Kimi }, cancel) {
            Ok(Reply::ProviderHome(base)) => Ok(base),
            Ok(_) | Err(Error::Unsupported) => Ok(None),
            Err(Error::Host(error)) if error.kind == HostErrorKind::Unsupported => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn whole(&self, port: &dyn WorkPort, cancel: &Cancellation, relative: &str, limit: u64) -> Result<Vec<u8>> {
        let size = self.verify(port, cancel, relative, false)?.size;
        if size > limit {
            return Err(Error::TooLarge);
        }
        self.slice(port, cancel, relative, 0..size, size)
    }

    pub(super) fn kimi_stamp(&self, port: &dyn WorkPort, cancel: &Cancellation, relative: &str) -> Result<(u64, i64)> {
        let Some(folder) = folder(relative).filter(|_| self.format == Format::Kimi) else { return Ok((0, 0)) };
        let stat = optional(self.verify(port, cancel, &format!("{folder}/state.json"), false))?;
        Ok(stat.map_or((0, 0), |stat| (stat.size, stat.modified_ms)))
    }

    pub(super) fn kimi_describe(&self, port: &dyn WorkPort, cancel: &Cancellation, relative: &str, parser: &mut Parser) -> Result<()> {
        let Some(folder) = folder(relative).filter(|_| self.format == Format::Kimi) else { return Ok(()) };
        let session = folder.rsplit('/').next().unwrap_or_default();
        let bytes = optional(self.whole(port, cancel, &format!("{folder}/state.json"), State::LIMIT))?;
        match bytes.and_then(|bytes| State::parse(&bytes, session)) {
            Some(state) => parser.describe(&state),
            None => parser.note_problem(),
        }
        Ok(())
    }

    fn kimi_media(&self, port: &dyn WorkPort, cancel: &Cancellation, folder: &str, agent: &str, media: Media<'_>, left: u64) -> Result<ImageSource> {
        let limit = IMAGE.min(left);
        match media {
            Media::Blob { media_type, hash } => {
                let bytes = self.whole(port, cancel, &format!("{folder}/agents/{agent}/blobs/{hash}"), limit)?;
                let digest: [u8; 32] = Sha256::digest(STANDARD.encode(&bytes)).into();
                if digest.iter().map(|byte| format!("{byte:02x}")).collect::<String>() != hash {
                    return Err(Error::InvalidData);
                }
                Ok(ImageSource::Encoded { media_type: media_type.into(), bytes: bytes.into() })
            }
            Media::File(id) => {
                let meta = self.whole(port, cancel, &format!("{folder}/media/meta/{id}.json"), 64 << 10)?;
                let meta = serde_json::from_slice(&meta).map_err(|_| Error::InvalidData)?;
                let (name, media_type) = kimi::media_file(id, &meta).ok_or(Error::InvalidData)?;
                let bytes = self.whole(port, cancel, &format!("{folder}/media/{name}"), limit)?;
                Ok(ImageSource::Encoded { media_type: media_type.into(), bytes: bytes.into() })
            }
        }
    }

    fn kimi_images(&self, port: &dyn WorkPort, cancel: &Cancellation, folder: &str, agent: &str, archive: &mut Archive, left: &mut u64) -> Result<()> {
        for (_, record) in &mut archive.records {
            cancel.check()?;
            let Record::Image { image, .. } = record else { continue };
            let found = match image {
                ImageSource::Remote(url) => match kimi::media(url) {
                    Some(media) => optional(self.kimi_media(port, cancel, folder, agent, media, *left))?,
                    None => None,
                },
                _ => continue,
            };
            match found {
                Some(ImageSource::Encoded { media_type, bytes }) if !bytes.is_empty() => {
                    *left = left.saturating_sub(bytes.len() as u64);
                    *image = ImageSource::Encoded { media_type, bytes };
                }
                _ => {
                    archive.warnings = archive.warnings.saturating_add(1);
                    *record = Record::Notice(MISSING_IMAGE.into());
                }
            }
        }
        Ok(())
    }

    pub(super) fn kimi_load(&self, port: &dyn WorkPort, cancel: &Cancellation, row: &Preview) -> Result<(Loaded, ImportStamp)> {
        if row.source.profile != self.profile {
            return Err(Error::TargetMismatch);
        }
        let relative = self.relative(&row.file)?.to_owned();
        let folder = folder(&relative).ok_or(Error::InvalidData)?;
        let Parsed { parser, stat, digest, .. } = self.parse(port, cancel, &relative, None)?;
        let (mut archive, extras) = parser.finish_with_extras().map_err(parse_error)?;
        if archive.preview.source.session != row.source.session || archive.preview.count == Some(0) {
            return Err(Error::InvalidData);
        }
        archive.preview.lineage.legacy_profiles = self.legacy.clone();
        let mut stamp = ImportStamp {
            record_digest: Some(lineage::record_digest(&archive.records)),
            recovered: row.lineage.recovered,
            grouped: false,
            relative: relative.clone(),
            size: stat.size,
            modified_ms: stat.modified_ms,
            digest,
            records: archive.records.len(),
            account: None,
        };
        let root = archive.preview.source.session.clone();
        let (mut references, mut images) = (0, IMAGES);
        self.kimi_images(port, cancel, folder, "main", &mut archive, &mut images)?;
        self.filter_attachments(port, cancel, &mut archive, &mut references)?;
        let mut loaded = Loaded { marks: extras.marks, ..archive.into() };
        let mut waiting: VecDeque<(Option<String>, Spawn)> = extras.spawns.into_iter().map(|spawn| (None, spawn)).collect();
        let mut records = loaded.records.len();
        while let Some((owner, spawn)) = waiting.pop_front() {
            cancel.check()?;
            let key = agent_key(&root, &spawn.agent);
            if loaded.workers.contains_key(&key) {
                continue;
            }
            if loaded.workers.len() >= AGENTS {
                loaded.warnings = loaded.warnings.saturating_add(1);
                break;
            }
            let path = format!("{folder}/agents/{}/wire.jsonl", spawn.agent);
            let parsed = self.verify(port, cancel, &path, false).and_then(|stat| self.parse_file(port, cancel, &path, stat, ReadMode::Full(None)));
            let parsed = optional(parsed.and_then(|parsed| parsed.parser.finish_with_extras().map_err(parse_error)))?;
            let (mut agent, nested) = match parsed.filter(|(agent, _)| !agent.records.is_empty() && records + agent.records.len() <= 32768) {
                Some((mut agent, extras)) => {
                    records += agent.records.len();
                    self.kimi_images(port, cancel, folder, &spawn.agent, &mut agent, &mut images)?;
                    self.filter_attachments(port, cancel, &mut agent, &mut references)?;
                    (agent, extras.spawns)
                }
                None => {
                    let preview = Preview { lineage: Default::default(), file: self.file(&path), count: Some(0), ..loaded.preview.clone() };
                    let notice = Record::Notice(phrase!("The CLI did not save this agent's messages.", "CLI не сохранил сообщения этого агента.").into());
                    (Archive { preview, records: vec![(spawn.started_ms, notice)], warnings: 1, agents: Vec::new() }, Vec::new())
                }
            };
            let parent = spawn.parent.clone().filter(|parent| loaded.workers.contains_key(&agent_key(&root, parent))).or(owner);
            agent.preview.source.session = key.clone();
            agent.preview.source.agent = (!spawn.title.is_empty()).then(|| spawn.title.clone());
            agent.preview.at_ms = spawn.started_ms;
            agent.preview.lineage.parent = Some(parent.map_or_else(|| root.clone(), |parent| agent_key(&root, &parent)));
            agent.preview.lineage.outcome = Some(spawn.status);
            loaded.warnings = loaded.warnings.saturating_add(agent.warnings);
            loaded.agents.push(agent);
            waiting.extend(nested.into_iter().map(|nested| (Some(spawn.agent.clone()), nested)));
            loaded.workers.insert(key, spawn);
        }
        stamp.grouped = !loaded.agents.is_empty();
        Ok((loaded, stamp))
    }

    pub(super) fn kimi_compared(&self, port: &dyn WorkPort, cancel: &Cancellation, relative: &str, source: &syntra_core::records::HistorySource, stamp: Option<&ImportStamp>) -> std::result::Result<(Archive, FileStat, Difference, usize), Problem> {
        let problem = comparison::read_problem;
        let Parsed { parser, stat, digest, .. } = self.parse(port, cancel, relative, stamp.map(|stamp| stamp.size)).map_err(problem)?;
        if !parser.matches_source(&syntra_core::records::HistorySource { profile: self.profile, ..source.clone() }) {
            return Err(Problem::IdentityChanged);
        }
        let mut archive = parser.import().map_err(|issue| problem(parse_error(issue)))?;
        let (difference, first) = match stamp {
            None => (Difference::Unverified, archive.records.len()),
            Some(stamp) if stamp.size > stat.size || stamp.digest != digest => (Difference::Diverged, 0),
            Some(stamp) if stamp.size == stat.size => (Difference::Identical, archive.records.len()),
            Some(stamp) if archive.records.get(..stamp.records).is_some_and(|known| Some(lineage::record_digest(known)) == stamp.record_digest) => (Difference::Appended, stamp.records),
            Some(stamp) if source.directory.is_empty() => {
                let texts = archive.records.iter().enumerate().filter(|(_, (_, record))| matches!(record, Record::User { .. } | Record::Assistant { .. }));
                let first = if stamp.records == 0 { Some(0) } else { texts.map(|(index, _)| index + 1).nth(stamp.records - 1) };
                first.map_or((Difference::Diverged, 0), |first| (Difference::Appended, first))
            }
            Some(_) => (Difference::Diverged, 0),
        };
        self.filter_attachments(port, cancel, &mut archive, &mut 0).map_err(problem)?;
        Ok((archive, stat, difference, first))
    }
}

pub(super) struct Replay {
    marks: std::iter::Peekable<std::vec::IntoIter<Mark>>,
    workers: HashMap<NativeId, Spawn>,
    usage: bool,
    session: SessionId,
}

impl Replay {
    pub(super) fn split(loaded: Loaded, session: SessionId, state: &mut SessionState, usage: bool) -> (Archive, Self) {
        let Loaded { preview, records, warnings, agents, marks, workers } = loaded;
        if !marks.is_empty() {
            state.connecting(ConnectionId(0));
        }
        (Archive { preview, records, warnings, agents }, Self { marks: marks.into_iter().peekable(), workers, usage, session })
    }

    pub(super) fn worker(&mut self, session: &NativeId, worker: &mut Worker) {
        let Some(spawn) = self.workers.remove(session) else { return };
        worker.operation = spawn.operation;
        worker.role = spawn.role;
        worker.summary = spawn.summary;
        worker.started_ms = Some(spawn.started_ms);
        worker.ended_ms = spawn.ended_ms.or(worker.ended_ms);
    }

    pub(super) fn until(&mut self, index: usize, state: &mut SessionState, local: impl Fn(&str) -> String) {
        while let Some(mark) = self.marks.next_if(|mark| mark.before <= index) {
            self.apply(mark, state, &local);
        }
    }

    fn apply(&self, mark: Mark, state: &mut SessionState, local: &impl Fn(&str) -> String) {
        let (session, at_ms) = (self.session, mark.at_ms);
        let send = |state: &mut SessionState, event| state.apply(SessionEvent { session, connection: ConnectionId(0), at_ms, scope: Scope::Foreground, event });
        match mark.action {
            Action::Event(AgentEvent::TurnUsage { .. }) if !self.usage => {}
            Action::Event(mut event) => {
                match &mut event {
                    AgentEvent::PlanProposed { text, .. } if text.contains('\u{1e}') => *text = local(text).into(),
                    AgentEvent::TurnEnded { outcome: TurnOutcome::Failed { message }, .. } => *message = local(message),
                    _ => {}
                }
                send(state, event);
            }
            Action::Question { request, reply } => {
                let id = request.id;
                send(state, AgentEvent::ApprovalRequested(request));
                let resolution = match &reply {
                    Answer::Answered(answers) => {
                        state.question_reply(id, answers);
                        state.answered(id);
                        ApprovalResolution::Answered
                    }
                    Answer::Dismissed => ApprovalResolution::Denied,
                    Answer::Withdrawn => ApprovalResolution::Withdrawn,
                };
                send(state, AgentEvent::ApprovalResolved { id, resolution });
                if resolution == ApprovalResolution::Answered {
                    state.approval_written(id);
                }
            }
        }
    }
}

pub(super) fn stored(batches: &mut [syntra_core::session::Batch]) {
    use syntra_core::session::Change;
    for batch in batches {
        if batch.changes.iter().any(|change| matches!(change, Change::Status(_) | Change::Question(_))) {
            let changes = batch.changes.iter().filter(|change| !matches!(change, Change::Status(_) | Change::Question(_))).cloned().collect();
            batch.changes = Arc::new(changes);
        }
    }
}

impl Engine {
    pub(in crate::runtime) fn continue_import(&mut self, session: SessionId, original: bool) {
        if let Err(text) = self.continue_kimi(session, original) {
            let text = self.local(text);
            self.failure(Some(session), text);
        }
    }

    fn continue_kimi(&mut self, id: SessionId, original: bool) -> std::result::Result<(), &'static str> {
        const CHANGED: &str = phrase!("This chat can no longer continue the Kimi conversation: it already has its own thread or is being changed.", "Этот чат уже нельзя связать с исходной сессией Kimi: у него есть своя ветка или он сейчас изменяется.");
        const FOLDER: &str = phrase!("The Kimi conversation belongs to another folder. Import it into the project with that folder to continue it.", "Сессия Kimi относится к другой папке. Чтобы продолжить её, импортируйте чат в проект с этой папкой.");
        const UNKNOWN: &str = phrase!(
            "This chat was imported before Syntra recorded the Kimi folder. Delete this copy and import the conversation again to continue it as a copy.",
            "Этот чат импортирован до того, как Syntra стала сохранять папку Kimi. Чтобы продолжить его как копию, удалите этот чат и импортируйте сессию заново."
        );
        const OPEN: &str = phrase!("Another Syntra chat already uses this Kimi session.", "Эту сессию Kimi уже использует другой чат Syntra.");
        let live = self.sessions.get(&id);
        if live.is_some_and(|slot| !fork::idle(slot)) || self.storage.deleting(id) || self.queues.contains_key(&id) {
            return Err(CHANGED);
        }
        let meta = live.map(|slot| &slot.meta).or_else(|| self.saved.get(&id).map(|(meta, _)| meta)).ok_or(CHANGED)?;
        let source = meta.history.source.clone().filter(|_| meta.provider == ProviderKind::Kimi && meta.external_id.is_none() && meta.history.forked_from.is_none() && meta.history.previous.is_empty() && !meta.archived).ok_or(CHANGED)?;
        if meta.root.path.is_empty() || !source.directory.is_empty() && !path_eq(&meta.root.target, &source.directory, &meta.root.path) {
            return Err(FOLDER);
        }
        if source.directory.is_empty() && !original {
            return Err(UNKNOWN);
        }
        let taken = |other: &SessionMeta| other.id != id && other.provider == ProviderKind::Kimi && other.root.target == meta.root.target && other.external_id.as_ref() == Some(&source.session);
        if original && (self.duplicate(&meta.quota_scope(), id, &source.session) || self.saved.values().map(|(meta, _)| meta).chain(self.sessions.values().map(|slot| &slot.meta)).any(taken)) {
            return Err(OPEN);
        }
        let reopen = live.is_some();
        if reopen {
            self.release(id);
        }
        let facts = self.saved.get(&id).and_then(|(meta, _)| self.facts.get(&meta.root.target)).cloned().map(Arc::new);
        let Some((meta, _)) = self.saved.get_mut(&id).filter(|(meta, _)| meta.external_id.is_none()) else { return Err(CHANGED) };
        if original {
            meta.external_id = Some(source.session);
            meta.facts = facts.or(meta.facts.take());
        } else {
            Arc::make_mut(&mut meta.history).forked_from = Some(source.session);
        }
        let meta = meta.clone();
        self.emit(Update::SessionMeta(meta.clone()));
        self.write(Write::History { expected: None, meta: Box::new(meta.clone()), boundary: None });
        if reopen {
            self.open(meta, Open::New { wanted: NativeId::unique() });
        }
        Ok(())
    }
}
