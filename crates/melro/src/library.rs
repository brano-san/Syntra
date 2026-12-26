use crate::runtime::ports::{Ack, Error, Result, StorePort, Write};
use crossbeam_channel::{Sender, unbounded};
use melro_core::event::Scope;
use melro_core::ids::{ProjectId, SessionId, WindowId, WorkspaceId};
use melro_core::records::{Leaf, OperationField, Project, Workspace};
use melro_core::target::{Target, TargetPath};
use melro_core::transcript::{Block, Body};
use melro_store::{Reads, Store, Ticket};
use melro_ui::effect::{Effect, HistoryHit, Update};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

pub const WINDOW: WindowId = WindowId(1);
const HISTORY_LIMIT: u32 = 200;

enum After {
    Nothing,
    Meta(SessionId),
    Updates(Vec<Update>),
}

struct Receipt {
    ticket: u64,
    written: Option<Ticket<()>>,
    forgiving: bool,
    after: After,
}

pub struct Library {
    store: Arc<Store>,
    projects: HashMap<ProjectId, Project>,
    receipts: Sender<Receipt>,
}

impl From<melro_store::Error> for Error {
    fn from(error: melro_store::Error) -> Self {
        match error {
            melro_store::Error::Busy => Self::Busy,
            melro_store::Error::Closed => Self::Closed,
            melro_store::Error::Cancelled => Self::Cancelled,
            melro_store::Error::TooLarge => Self::TooLarge,
            other => Self::Service(other.to_string()),
        }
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

impl Receipt {
    fn settle(self, store: &Reads) -> Result<Vec<Update>> {
        if let Some(written) = self.written {
            match written.wait() {
                Err(melro_store::Error::Missing | melro_store::Error::Trashed) if self.forgiving => return Ok(Vec::new()),
                outcome => outcome?,
            }
        }
        Ok(match self.after {
            After::Nothing => Vec::new(),
            After::Updates(updates) => updates,
            After::Meta(session) => vec![Update::SessionMeta(store.load(session)?.wait()?.meta)],
        })
    }
}

impl Library {
    pub fn new(store: Arc<Store>, projects: &[Project], acks: Sender<Ack>) -> std::io::Result<Self> {
        let (receipts, waiting) = unbounded::<Receipt>();
        let reads = (**store).clone();
        thread::Builder::new().name("store-acks".into()).spawn(move || {
            for receipt in waiting {
                let ticket = receipt.ticket;
                if acks.send(Ack { ticket, result: receipt.settle(&reads) }).is_err() {
                    break;
                }
            }
        })?;
        Ok(Self { store, projects: projects.iter().map(|project| (project.id, project.clone())).collect(), receipts })
    }

    fn known(&self, project: Option<ProjectId>, root: &TargetPath) -> Option<(ProjectId, WorkspaceId)> {
        let within = |candidate: &&Project| project.is_none_or(|id| candidate.id == id);
        self.projects.values().filter(within).find_map(|known| known.workspaces.iter().find(|w| w.root == *root).map(|w| (known.id, w.id)))
    }

    fn add_workspace(&mut self, project: Option<ProjectId>, root: TargetPath) -> Result<(Option<Ticket<()>>, After)> {
        if let Some((project, workspace)) = self.known(project, &root) {
            return Ok((None, After::Updates(vec![Update::WorkspaceAdded { project, workspace }])));
        }
        let workspace = Workspace { id: WorkspaceId::fresh(), root };
        let added = workspace.id;
        let (ticket, project) = match project {
            Some(id) => {
                let ticket = self.store.add_workspace(id, workspace.clone())?;
                let known = self.projects.get_mut(&id).ok_or(Error::InvalidData)?;
                known.workspaces.push(workspace);
                (ticket, known.clone())
            }
            None => {
                let order = self.projects.values().map(|known| known.order).max().unwrap_or_default() + 1;
                let name = folder_name(&workspace.root.target, &workspace.root.path);
                let project = Project { id: ProjectId::fresh(), name, workspaces: vec![workspace], icon_revision: 0, has_icon: false, collapsed: false, archived: false, order };
                let ticket = self.store.create_project(project.clone())?;
                self.projects.insert(project.id, project.clone());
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
            Effect::DeleteSession { session } => self.store.delete_session(session, now_ms())?,
            Effect::SaveProject(mut project) => {
                if let Some(known) = self.projects.get(&project.id) {
                    project.icon_revision = known.icon_revision;
                    project.has_icon = known.has_icon;
                }
                self.projects.insert(project.id, project.clone());
                self.store.edit_project(project)?
            }
            Effect::DeleteProject { project } => {
                self.projects.remove(&project);
                self.store.delete_project(project)?
            }
            Effect::SaveDraft { session, draft } => self.store.save_draft(session, draft)?,
            Effect::SaveView { session, at_revision, view } => self.store.save_view(session, at_revision, view)?,
            Effect::SaveLayout(layout) => self.store.save_layout(WINDOW, layout)?,
            Effect::SaveSettings(settings) => self.store.save_settings(settings)?,
            _ => return Err(Error::Unsupported),
        };
        Ok((Some(ticket), After::Nothing))
    }

    fn icon(&mut self, project: ProjectId, original: Option<Vec<u8>>) -> Result<(Option<Ticket<()>>, After)> {
        let known = self.projects.get_mut(&project).ok_or(Error::InvalidData)?;
        known.icon_revision += 1;
        known.has_icon = original.is_some();
        let known = known.clone();
        Ok((Some(self.store.set_icon(project, known.icon_revision, original)?), After::Updates(vec![Update::Project(known)])))
    }
}

impl StorePort for Library {
    fn send(&mut self, ticket: u64, write: Write) -> Result<()> {
        let forgiving = matches!(&write, Write::Save(Effect::SaveDraft { .. } | Effect::SaveView { .. } | Effect::DeleteSession { .. }));
        let (written, after) = match write {
            Write::Commit(batches) => (Some(self.store.commit(batches, |_, _| {})?), After::Nothing),
            Write::Submit { batch, draft_revision } => (Some(self.store.submit(batch, draft_revision)?), After::Nothing),
            Write::BindExternal { session, external, facts } => (Some(self.store.bind_external(session, external, facts)?), After::Nothing),
            Write::Facts { target, facts } => (Some(self.store.contact(target, facts)?), After::Nothing),
            Write::Create(meta) => (Some(self.store.create_session(meta)?), After::Nothing),
            Write::Save(effect) => self.save(effect)?,
            Write::Icon { project, original } => self.icon(project, original)?,
            Write::Quota(quota) => (Some(self.store.save_quota(quota)?), After::Nothing),
            Write::Flush => (Some(self.store.request_flush()?), After::Nothing),
        };
        self.receipts.send(Receipt { ticket, written, forgiving, after }).map_err(|_| Error::Closed)
    }
}

#[derive(Clone)]
pub struct Shelf(Reads);

impl Shelf {
    pub fn new(store: &Store) -> Self {
        Self((*store).clone())
    }

    fn whole(&self, session: SessionId, stream: &Scope, block: &Block, leaf: Leaf, total: u64) -> Result<Arc<str>> {
        let page = self.0.read_leaf(session, stream.clone(), block.id, leaf, 0, total.min(melro_store::PAGE_LIMIT as u64) as u32)?.wait()?;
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

    pub fn answer(&self, effect: Effect) -> Result<Update> {
        Ok(match effect {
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
                let hits = self.0.search(query.clone(), HISTORY_LIMIT)?.wait()?;
                let complete = hits.len() < HISTORY_LIMIT as usize;
                let hits = hits.into_iter().filter(|hit| hit.stream == Scope::Foreground).map(|hit| HistoryHit { session: hit.session, block: hit.block, excerpt: hit.excerpt }).collect();
                Update::HistoryHits { query, hits, complete }
            }
            Effect::FindInSession { session, query } => {
                let blocks = self.0.find(session, Scope::Foreground, query.clone())?.wait()?;
                Update::SessionHits { session, query, blocks, complete: true }
            }
            _ => return Err(Error::Unsupported),
        })
    }

    pub fn icon(&self, project: ProjectId) -> Result<Option<Vec<u8>>> {
        Ok(self.0.icon(project)?.wait()?.map(|icon| icon.original))
    }
}
