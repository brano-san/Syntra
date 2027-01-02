use crate::runtime::ports::{Ack, Error, Result, StorePort, Write};
use crossbeam_channel::{Sender, bounded};
use syntra_core::event::Scope;
use syntra_core::phrase;
use syntra_core::ids::{ProjectId, SessionId, WindowId, WorkspaceId};
use syntra_core::records::{Leaf, OperationField, Project, Workspace};
use syntra_core::target::{Target, TargetPath};
use syntra_core::transcript::{Block, Body};
use syntra_store::{Reads, Store, Ticket};
use syntra_ui::effect::{Effect, HistoryHit, IconState, Update};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

mod export;

pub const WINDOW: WindowId = WindowId(1);
const HISTORY_LIMIT: u32 = 200;
const SQLITE_CONSTRAINT_FOREIGNKEY: i32 = 787;

enum After {
    Nothing,
    Meta(SessionId),
    Updates(Vec<Update>),
}

pub struct Library {
    writes: Sender<(u64, Write)>,
}

struct Writer {
    store: Arc<Store>,
    projects: HashMap<ProjectId, Project>,
}

impl From<syntra_store::Error> for Error {
    fn from(error: syntra_store::Error) -> Self {
        match error {
            syntra_store::Error::Busy => Self::Busy,
            syntra_store::Error::Closed => Self::Closed,
            syntra_store::Error::Cancelled => Self::Cancelled,
            syntra_store::Error::TooLarge => Self::TooLarge,
            other => Self::Service(other.to_string()),
        }
    }
}

fn missing_project() -> Error {
    Error::Service(phrase!("This project is no longer available. Reopen the project list.", "Проект больше недоступен. Откройте список проектов заново.").into())
}

fn search_error(error: syntra_store::Error) -> Error {
    match error {
        syntra_store::Error::TooLarge => Error::Service(phrase!("Shorten the history search to 32 words and 4096 bytes.", "Сократите запрос к истории до 32 слов и 4096 байт.").into()),
        other => other.into(),
    }
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_millis() as i64)
}

fn folder_name(target: &Target, path: &str) -> String {
    let name = path.rsplit(['/', '\\']).find(|part| !part.is_empty()).unwrap_or(path);
    match target {
        Target::Wsl(wsl) if path == "/" => wsl.distro.to_string(),
        _ => name.to_owned(),
    }
}

impl Library {
    pub fn new(store: Arc<Store>, projects: &[Project], acks: Sender<Ack>) -> std::io::Result<Self> {
        let (writes, waiting) = bounded(1024);
        let mut writer = Writer { store, projects: projects.iter().map(|project| (project.id, project.clone())).collect() };
        thread::Builder::new().name("store-acks".into()).spawn(move || {
            for (ticket, write) in waiting {
                let closing = matches!(write, Write::Flush);
                let result = writer.apply(write);
                if closing {
                    drop(writer);
                    let _ = acks.send(Ack { ticket, result });
                    break;
                }
                if acks.send(Ack { ticket, result }).is_err() {
                    break;
                }
            }
        })?;
        Ok(Self { writes })
    }
}

impl StorePort for Library {
    fn send(&mut self, ticket: u64, write: Write) -> Result<()> {
        self.writes.try_send((ticket, write)).map_err(|e| if e.is_full() { Error::Busy } else { Error::Closed })
    }
}

impl Writer {
    fn known(&self, project: Option<ProjectId>, root: &TargetPath) -> Option<(ProjectId, WorkspaceId)> {
        let within = |candidate: &&Project| project.is_none_or(|id| candidate.id == id);
        self.projects.values().filter(within).find_map(|known| known.workspaces.iter().find(|w| w.root == *root).map(|w| (known.id, w.id)))
    }

    fn add_workspace(&mut self, project: Option<ProjectId>, root: TargetPath) -> Result<(Option<Ticket<()>>, After)> {
        if root.target.is_local() && syntra_host::unfinished_copy(&root.path) {
            let reason = phrase!("Git has not finished this working copy, so files are missing.", "Git не закончил эту рабочую копию, часть файлов отсутствует.");
            return Err(Error::Service(reason.into()));
        }
        if let Some((project, workspace)) = self.known(project, &root) {
            let added = Update::WorkspaceAdded { project, workspace };
            if let Some(mut restored) = self.projects.get(&project).filter(|p| p.archived).cloned() {
                restored.archived = false;
                return Ok((Some(self.store.edit_project(restored.clone())?), After::Updates(vec![Update::Project(restored), added])));
            }
            return Ok((None, After::Updates(vec![added])));
        }
        let workspace = Workspace { id: WorkspaceId::fresh(), root };
        let added = workspace.id;
        let (ticket, project) = match project {
            Some(id) => {
                let ticket = self.store.add_workspace(id, workspace.clone())?;
                let mut known = self.projects.get(&id).cloned().ok_or_else(missing_project)?;
                known.workspaces.push(workspace);
                (ticket, known)
            }
            None => {
                let order = self.projects.values().map(|known| known.order).max().unwrap_or_default() + 1;
                let name = folder_name(&workspace.root.target, &workspace.root.path);
                let project = Project { id: ProjectId::fresh(), name, workspaces: vec![workspace], icon_revision: 0, has_icon: false, collapsed: false, archived: false, order };
                let ticket = self.store.create_project(project.clone())?;
                (ticket, project)
            }
        };
        let id = project.id;
        Ok((Some(ticket), After::Updates(vec![Update::Project(project), Update::WorkspaceAdded { project: id, workspace: added }])))
    }

    fn save(&mut self, effect: Effect) -> Result<(Option<Ticket<()>>, After)> {
        let ticket = match effect {
            Effect::AddWorkspace { project, target, path } => return self.add_workspace(project, TargetPath { target, path: path.into() }),
            Effect::EditSession { session, edit } => return Ok((Some(self.store.edit_session(session, edit)?), After::Meta(session))),
            Effect::ClearSession { session, revision, .. } => self.store.clear_session(session, revision)?,
            Effect::DeleteSession { session } => self.store.delete_session(session, now_ms())?,
            Effect::PlaceChat(placement) => self.store.place_chat(placement)?,
            Effect::OrderProjects(ids) => {
                self.store.order_projects(ids.clone())?.wait()?;
                for (index, id) in ids.iter().enumerate() {
                    if let Some(project) = self.projects.get_mut(id) {
                        project.order = index as i64 + 1;
                    }
                }
                return Ok((None, After::Nothing));
            }
            Effect::SaveProject(mut project) => {
                if let Some(known) = self.projects.get(&project.id) {
                    project.order = known.order;
                    project.icon_revision = known.icon_revision;
                    project.has_icon = known.has_icon;
                }
                self.store.edit_project(project.clone())?.wait()?;
                self.projects.insert(project.id, project);
                return Ok((None, After::Nothing));
            }
            Effect::DeleteProject { project } => match self.store.delete_project(project)?.wait() {
                Ok(()) => {
                    self.projects.remove(&project);
                    return Ok((None, After::Updates(vec![Update::ProjectDeleted(project)])));
                }
                Err(syntra_store::Error::Database(error)) if error.sqlite_error().is_some_and(|e| e.extended_code == SQLITE_CONSTRAINT_FOREIGNKEY) => {
                    let mut retained = self.projects.get(&project).cloned().ok_or_else(missing_project)?;
                    retained.archived = true;
                    return Ok((Some(self.store.edit_project(retained.clone())?), After::Updates(vec![Update::Project(retained)])));
                }
                Err(e) => return Err(e.into()),
            },
            Effect::SaveDraft { session, draft } => self.store.save_draft(session, draft)?,
            Effect::SaveView { session, at_revision, view } => self.store.save_view(session, at_revision, view)?,
            Effect::SaveLayout(layout) => self.store.save_layout(WINDOW, layout)?,
            Effect::SaveSettings(settings) => self.store.save_settings(*settings)?,
            _ => return Err(Error::Unsupported),
        };
        Ok((Some(ticket), After::Nothing))
    }

    fn icon(&mut self, project: ProjectId, original: Option<Vec<u8>>, source: Option<Vec<u8>>, icon: IconState, info: Option<syntra_ui::effect::IconInfo>) -> Result<(Option<Ticket<()>>, After)> {
        let known = self.projects.get(&project).ok_or_else(missing_project)?;
        let revision = known.icon_revision.checked_add(1).ok_or_else(|| Error::Service(phrase!("This project has reached the icon revision limit.", "Достигнут предел числа версий значка этого проекта.").into()))?;
        let has_icon = original.is_some();
        let ticket = self.store.set_icon_source(project, revision, original, source)?;
        Ok((Some(ticket), After::Updates(vec![Update::IconSaved { project, revision, has_icon }, Update::IconSource { project, info }, Update::ProjectIcon { project, icon }])))
    }
}

impl Writer {
    fn complete_history(&self, ticket: Ticket<()>) -> Result<()> {
        if let Err(error) = ticket.wait() {
            return Err(self.store.flush().err().unwrap_or(error).into());
        }
        Ok(())
    }

    fn commit(&self, batches: Vec<syntra_core::session::Batch>) -> Result<Vec<Update>> {
        let shared = batches.first().is_some_and(|first| batches.iter().any(|b| b.session != first.session));
        if !shared {
            self.complete_history(self.store.commit_buffered(batches)?)?;
            return Ok(Vec::new());
        }
        if self.store.commit_buffered(batches.clone()).map_err(Error::from).and_then(|ticket| self.complete_history(ticket)).is_ok() {
            return Ok(Vec::new());
        }
        let mut groups = HashMap::<_, Vec<_>>::new();
        for batch in batches {
            groups.entry(batch.session).or_default().push(batch);
        }
        let mut failures = HashMap::new();
        for (id, batches) in groups {
            if let Err(error) = self.store.commit_buffered(batches).map_err(Error::from).and_then(|ticket| self.complete_history(ticket)) {
                failures.insert(id, error.to_string());
            }
        }
        if failures.is_empty() {
            Ok(Vec::new())
        } else {
            Err(Error::CommitFailures(failures))
        }
    }

    fn apply(&mut self, write: Write) -> Result<Vec<Update>> {
        let forgiving = matches!(&write, Write::Save(Effect::SaveDraft { .. } | Effect::SaveView { .. } | Effect::DeleteSession { .. } | Effect::ClearSession { .. }));
        let (written, after) = match write {
            Write::Import { session, batches, .. } => (Some(self.store.import_session(session.meta, batches)?), After::Nothing),
            Write::History { meta, expected, boundary } => (Some(self.store.set_history(*meta, expected, boundary)?), After::Nothing),
            Write::Commit(batches) => return self.commit(batches),
            Write::Submit { batch, draft_revision } => {
                self.complete_history(self.store.submit(batch, draft_revision)?)?;
                return Ok(Vec::new());
            }
            Write::Reload(id) => {
                self.store.settle_disconnected(id, now_ms())?.wait()?;
                let s = self.store.load(id)?.wait()?;
                let stored = Box::new(syntra_ui::effect::StoredSession { meta: s.meta, revision: s.revision, blocks: s.blocks, workers: s.workers, draft: s.draft, view: s.view });
                return Ok(vec![Update::HistoryReloaded { stored, streams: s.streams, failure: s.failure }]);
            }
            Write::BindExternal { session, external, facts } => (Some(self.store.bind_external(session, external, facts)?), After::Nothing),
            Write::Facts { target, facts } => (Some(self.store.contact(target, facts)?), After::Nothing),
            Write::Fork { parent, session, .. } => (Some(self.store.fork_session(parent, session.meta, session.blocks, session.draft)?), After::Nothing),
            Write::Create(meta) => (Some(self.store.create_session(meta)?), After::Nothing),
            Write::Save(effect) => self.save(effect)?,
            Write::Icon { project, original, source, icon, info } => self.icon(project, original, source, icon, info)?,
            Write::Decision(decision) => (Some(self.store.decision(decision)?), After::Nothing),
            Write::Quota(quota) => (Some(self.store.save_quota(quota)?), After::Nothing),
            Write::Limits(quota) | Write::Reserve(_, _, quota) => (Some(self.store.save_limits(quota)?), After::Nothing),
            Write::Checkpoint | Write::Flush => (Some(self.store.request_flush()?), After::Nothing),
        };
        if let Some(ticket) = written {
            match ticket.wait() {
                Err(syntra_store::Error::Missing | syntra_store::Error::Trashed) if forgiving => return Ok(Vec::new()),
                result => result?,
            }
        }
        Ok(match after {
            After::Nothing => Vec::new(),
            After::Meta(session) => vec![Update::SessionMeta(self.store.load(session)?.wait()?.meta)],
            After::Updates(updates) => {
                for update in &updates {
                    match update {
                        Update::Project(project) => {
                            self.projects.insert(project.id, project.clone());
                        }
                        Update::IconSaved { project, revision, has_icon } => {
                            if let Some(known) = self.projects.get_mut(project) {
                                known.icon_revision = *revision;
                                known.has_icon = *has_icon;
                            }
                        }
                        _ => {}
                    }
                }
                updates
            }
        })
    }
}

#[derive(Clone)]
pub struct Shelf(Reads);

impl Shelf {
    pub fn new(store: &Store) -> Self {
        Self((*store).clone())
    }

    fn whole(&self, session: SessionId, stream: &Scope, block: &Block, leaf: Leaf, total: u64) -> Result<Arc<str>> {
        let page = self.0.read_leaf(session, stream.clone(), block.id, leaf, 0, total.min(syntra_store::PAGE_LIMIT as u64) as u32)?.wait()?;
        Ok(page.text)
    }

    pub fn blocks(&self, session: SessionId, stream: &Scope, range: Range<u32>) -> Result<Vec<Arc<Block>>> {
        let mut found = self.0.blocks(session, stream.clone(), range)?.wait()?;
        for preview in found.previews {
            let Leaf::Operation { index, field, part } = preview.leaf else { continue };
            if field == OperationField::Output {
                continue;
            }
            let Some(at) = found.blocks.iter().position(|block| block.id == preview.block) else { continue };
            let text = self.whole(session, stream, &found.blocks[at], preview.leaf, preview.total)?;
            let block = Arc::make_mut(&mut found.blocks[at]);
            let Body::Work(group) = &mut block.body else { continue };
            let Some(record) = group.operations.get_mut(index as usize).map(Arc::make_mut) else { continue };
            match field {
                OperationField::Input => record.operation.input = Some(text),
                OperationField::Error => record.result.error = Some(text.to_string()),
                OperationField::Diff => {
                    if let Some(change) = record.result.changes.get_mut(part as usize) {
                        change.diff = Some(text);
                    }
                }
                OperationField::Title | OperationField::Output => {}
            }
        }
        Ok(found.blocks)
    }

    pub fn statistics(&self, request: u64, query: &syntra_core::statistics::Query, task: &syntra_core::statistics::Task, cancelled: impl Fn() -> bool) -> Result<Update> {
        Ok(Update::Statistics { request, report: Some(Arc::new(self.0.statistics(query, task, cancelled)?)) })
    }

    pub fn answer(&self, effect: Effect) -> Result<Update> {
        let _read = syntra_gfx::diagnostics::span("storage");
        Ok(match effect {
            Effect::LoadTurnUsage { session, block, request } => Update::TurnUsage { request, usage: self.0.usage(session, block)?.wait()? },
            Effect::LoadTurnGit { session, block, request } => Update::TurnGit { request, git: self.0.turn_git(session, block)?.wait()? },
            Effect::InspectTurn { session, block, request, native, russian, rewind, latest } => {
                let block = if latest { self.0.latest_turn(session)?.wait()? } else { Some(block) };
                let preview = match block {
                    Some(block) if rewind => self.0.rewind_preview(session, block)?.wait()?,
                    Some(block) => self.0.turn(session, block, native, russian)?.wait()?,
                    None => None,
                };
                Update::TurnDetails { request, preview: preview.map(Box::new) }
            }
            Effect::RestoreIcons(icons) => Update::RestoredIcons(icons.into_iter().map(|(id, key)| (id, key, self.icon(id))).collect()),
            Effect::LoadIndex { session, stream } => {
                let index = self.0.index(session, stream.clone())?.wait()?;
                Update::Index { session, stream, through: index.through, metas: index.metas }
            }
            Effect::LoadBlocks { session, stream, blocks: wanted } => {
                let blocks = self.blocks(session, &stream, wanted.clone())?;
                let end = blocks.last().map_or(wanted.end, |block| block.id.0 + 1);
                Update::Blocks { session, stream, requested: wanted.start..end, blocks }
            }
            Effect::LoadLeaf { session, stream, block, leaf, from, limit } => {
                let page = self.0.read_leaf(session, stream.clone(), block, leaf, from, limit)?.wait()?;
                Update::Leaf { session, stream, block, leaf, revision: page.revision, from: page.from, text: page.text, total: page.total }
            }
            Effect::SearchHistory { query } => {
                let hits = self.0.search(query.clone(), HISTORY_LIMIT).and_then(Ticket::wait).map_err(search_error)?;
                let complete = hits.len() < HISTORY_LIMIT as usize;
                let hits = hits.into_iter().filter(|hit| hit.stream == Scope::Foreground).map(|hit| HistoryHit { session: hit.session, block: hit.block, excerpt: hit.excerpt }).collect();
                Update::HistoryHits { query, hits, complete }
            }
            Effect::FindInSession { session, query } => {
                let blocks = self.0.find(session, Scope::Foreground, query.clone()).and_then(Ticket::wait).map_err(search_error)?;
                Update::SessionHits { session, query, blocks, complete: true }
            }
            _ => return Err(Error::Unsupported),
        })
    }

    pub fn icon(&self, project: ProjectId) -> IconState {
        match self.0.icon(project).and_then(Ticket::wait) {
            Ok(None) => IconState::Missing,
            Ok(Some(icon)) => match crate::runtime::decode_icon(&icon.original) {
                Ok(image) => syntra_ui::prepare_icon(image),
                Err(error) => IconState::Corrupt(error.to_string()),
            },
            Err(error) => IconState::Corrupt(Error::from(error).context(phrase!("Could not read the saved project icon.", "Не удалось прочитать сохранённый значок проекта.")).to_string()),
        }
    }
}
