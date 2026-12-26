use crate::{Style, corpus};
use syntra_core::{
    event::{ProviderKind, Scope, SessionEvent},
    ids::{ConnectionId, PaneId, ProjectId, SessionId, TabId, WindowId, WorkspaceId},
    layout::{Axis, Layout, LayoutState, Node, Pane, Split, Tab},
    session::SessionState,
    target::{Target, TargetPath},
};
use syntra_store::{Error, Language, Project, Result, SessionMeta, Settings, Store, Workspace};
use std::{fs, io, path::Path};

const START: i64 = 1_780_000_000_000;
pub const MARKER: &str = "syntra-lab.json";

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Seed {
    pub words: usize,
    pub sessions: usize,
    #[serde(default = "one")]
    pub large: usize,
}

fn one() -> usize {
    1
}

fn session(i: usize) -> SessionId {
    SessionId(100 + i as u64)
}

fn layout(count: usize) -> Result<Layout> {
    let children = (0..4)
        .map(|p| {
            let tabs: Vec<_> = (p..count).step_by(4).map(|i| Tab { id: TabId(10_000 + i as u64), session: Some(session(i)), pinned: false }).collect();
            Node::Pane(Pane { id: PaneId(20 + p as u64), active: tabs.first().map(|t| t.id), tabs })
        })
        .collect();
    Layout::try_from(LayoutState { root: Some(Node::Split(Split { axis: Axis::Horizontal, children, weights: vec![0.25; 4] })), focused: Some(PaneId(20)), ..Default::default() }).map_err(Error::Layout)
}

fn populate(store: &Store, i: usize, words: usize, style: Style) -> Result<()> {
    let session = session(i);
    let connection = ConnectionId(20_000 + i as u64);
    let mut state = SessionState::new(session, Default::default());
    state.connecting(connection);
    let mut events = corpus(words, style, 42 + i as u64).enumerate().peekable();
    while events.peek().is_some() {
        for (n, event) in events.by_ref().take(2048) {
            if !state.apply(SessionEvent { session, connection, scope: Scope::Foreground, at_ms: START + n as i64, event }) {
                return Err(Error::InvalidPatch);
            }
        }
        let batch = state.take_batch().ok_or(Error::InvalidPatch)?;
        let ticket = store.commit(vec![batch], |_, _| {})?;
        store.flush()?;
        ticket.wait()?;
    }
    Ok(())
}

impl Seed {
    pub fn create(&self, folder: &Path) -> Result<()> {
        if self.large == 0 || self.large > self.sessions || self.words == 0 || !(4..=1024).contains(&self.sessions) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "expected positive words, 4..1024 sessions and 1..sessions large chats").into());
        }
        fs::create_dir_all(folder)?;
        if fs::read_dir(folder)?.next().transpose()?.is_some() {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, "seed requires an empty directory").into());
        }
        let folder = std::path::absolute(folder)?;
        let db = folder.join("syntra.db");
        fs::File::create_new(&db)?;
        let store = Store::open(db)?;
        for i in 0..self.sessions {
            let p = (i % 4) as u64;
            let project = ProjectId(2 + p);
            let workspace = WorkspaceId(10 + p);
            let name = format!("Lab-{p}");
            let path = folder.join(&name);
            let root = TargetPath { target: Target::Local, path: path.to_str().ok_or(Error::InvalidData)?.into() };
            if i < 4 {
                fs::create_dir(&path)?;
                let workspaces = vec![Workspace { id: workspace, root: root.clone() }];
                store.create_project(Project { id: project, name, workspaces, icon_revision: 0, has_icon: false, collapsed: false, archived: false, order: p as i64 })?.wait()?;
            }
            let provider = if i.is_multiple_of(2) { ProviderKind::Claude } else { ProviderKind::Codex };
            store
                .create_session(SessionMeta {
                    history: Default::default(),
                    id: session(i),
                    project,
                    workspace,
                    root,
                    provider,
                    facts: None,
                    external_id: None,
                    title: format!("Chat {i:03}"),
                    titled_by_user: true,
                    settings: Default::default(),
                    pinned: false,
                    archived: false,
                    created_ms: START,
                    active_ms: START,
                })?
                .wait()?;
            let large = i < self.large;
            populate(
                &store,
                i,
                if large { self.words } else { self.words.min(1000) },
                if large && self.large >= 4 {
                    Style::Stress
                } else if large {
                    [Style::Mixed, Style::Code, Style::Tools][i]
                } else {
                    Style::Mixed
                },
            )?;
        }
        store.save_layout(WindowId(1), layout(self.sessions)?)?.wait()?;
        store.save_settings(Settings { sidebar_open: false, language: Language::English, ..Default::default() })?.wait()?;
        store.flush()?;
        drop(store);
        fs::write(folder.join(MARKER), serde_json::to_vec(self)?)?;
        Ok(())
    }
}
