use crate::*;
use syntra_core::{
    ids::{NativeId, ProjectId, WindowId},
    layout::{Layout, Node, Tab},
    target::{Target, TargetFacts, TargetPath},
    event::Scope,
};
use rusqlite::params;

fn identity(target: &Target) -> Result<Vec<u8>> {
    match target {
        Target::Local => Ok(vec![]),
        Target::Wsl(w) => encode(&(&w.registration, &w.user)),
    }
}
pub fn contact(db: &Connection, target: &Target, facts: &TargetFacts) -> Result<()> {
    let key = identity(target)?;
    let bound = db.query_row("SELECT facts FROM targets WHERE identity=?", [&key], |r| r.get::<_, Vec<u8>>(0)).optional()?;
    let bound: Option<TargetFacts> = bound.as_deref().map(decode).transpose()?;
    target.accepts(bound.as_ref(), facts).map_err(Error::TargetMismatch)?;
    db.execute("INSERT INTO targets VALUES(?,?,?) ON CONFLICT(identity) DO UPDATE SET target=excluded.target", (&key, encode(target)?, encode(facts)?))?;
    Ok(())
}

pub fn project(db: &Connection, p: Project, new: bool) -> Result<()> {
    let sql = if new { "INSERT INTO projects(id,name,collapsed,archived,ordinal) VALUES(?1,?2,?3,?4,?5)" } else { "UPDATE projects SET name=?2,collapsed=?3,archived=?4,ordinal=?5 WHERE id=?1" };
    if db.execute(sql, (p.id.0, p.name, p.collapsed, p.archived, p.order))? == 0 {
        return Err(Error::Missing);
    }
    high(db, p.id.0)?;
    for w in p.workspaces {
        if !new {
            let root = db.query_row("SELECT root FROM workspaces WHERE id=? AND project=?", (w.id.0, p.id.0), |r| r.get::<_, Vec<u8>>(0)).optional()?;
            if let Some(old) = root {
                if decode::<TargetPath>(&old)? != w.root {
                    return Err(Error::AlreadyBound);
                }
                continue;
            }
        }
        workspace(db, p.id, w)?;
    }
    Ok(())
}
pub fn workspace(db: &Connection, p: ProjectId, w: Workspace) -> Result<()> {
    db.execute("INSERT INTO workspaces VALUES(?,?,?)", (w.id.0, p.0, encode(&w.root)?))?;
    high(db, w.id.0)
}

pub fn set_icon(db: &Connection, p: ProjectId, revision: u32, bytes: Option<Vec<u8>>, source: Option<Vec<u8>>) -> Result<()> {
    if bytes.as_ref().is_some_and(|b| b.len() > PAGE_LIMIT) {
        return Err(Error::TooLarge);
    }
    let old = db.query_row("SELECT icon_revision FROM projects WHERE id=?", [p.0], |r| r.get::<_, u32>(0)).optional()?.ok_or(Error::Missing)?;
    if revision < old {
        return Ok(());
    }
    db.execute("UPDATE projects SET icon_revision=? WHERE id=?", (revision, p.0))?;
    if let Some(bytes) = bytes {
        db.execute("INSERT INTO icons VALUES(?,?,?) ON CONFLICT(project) DO UPDATE SET revision=excluded.revision,original=excluded.original", (p.0, revision, bytes))?;
        if let Some(source) = source {
            db.execute("INSERT INTO icon_sources VALUES(?,?) ON CONFLICT(project) DO UPDATE SET source=excluded.source", (p.0, source))?;
        } else {
            db.execute("DELETE FROM icon_sources WHERE project=?", [p.0])?;
        }
    } else {
        db.execute("DELETE FROM icons WHERE project=?", [p.0])?;
    }
    Ok(())
}
pub fn create(db: &Connection, m: SessionMeta) -> Result<()> {
    if let Some(review) = &m.history.review {
        let parent = metadata(db, review.parent)?;
        if m.provider != syntra_core::event::ProviderKind::Codex
            || parent.provider != m.provider
            || parent.root != m.root
            || parent.project != m.project
            || parent.workspace != m.workspace
            || parent.external_id.as_ref() != Some(&review.thread)
            || m.external_id.as_ref().is_none_or(|id| id == &review.thread)
            || m.history.login != parent.history.login
            || m.history.account != parent.history.account
            || m.settings.permissions != syntra_core::command::PermissionMode::ReadOnly
        {
            return Err(Error::InvalidData);
        }
    }
    if let Some(source) = &m.history.source {
        let duplicate = db
            .prepare_cached("SELECT 1 FROM sessions WHERE deleted_ms IS NULL AND target=? AND provider=? AND json_extract(CAST(meta AS TEXT),'$.history.source.session')=? AND json_extract(CAST(meta AS TEXT),'$.history.source.profile')=?")?
            .exists(params![identity(&m.root.target)?, m.provider.label(), source.session.as_str(), source.profile])?;
        if duplicate {
            return Err(Error::AlreadyBound);
        }
    }
    if m.projectless() {
        let marker = db.query_row("SELECT ordinal FROM projects WHERE id=?", [m.project.0], |r| r.get::<_, i64>(0)).optional()?;
        match marker {
            Some(i64::MIN) => {}
            Some(_) => return Err(Error::AlreadyBound),
            None => {
                db.execute("INSERT INTO projects(id,name,collapsed,archived,ordinal) VALUES(?,'',1,1,?)", (m.project.0, i64::MIN))?;
                workspace(db, m.project, Workspace { id: m.workspace, root: m.root.clone() })?;
            }
        }
    }
    let root = db.query_row("SELECT root FROM workspaces WHERE id=? AND project=? AND project NOT IN removed_projects", (m.workspace.0, m.project.0), |r| r.get::<_, Vec<u8>>(0)).optional()?.ok_or(Error::Missing)?;
    if decode::<TargetPath>(&root)? != m.root {
        return Err(Error::AlreadyBound);
    }
    if let Some(facts) = m.facts.as_ref() {
        contact(db, &m.root.target, facts)?
    }
    db.execute(
        "INSERT INTO sessions(id,project,workspace,target,provider,external_id,title,meta,active_ms) VALUES(?,?,?,?,?,?,?,?,?)",
        params![m.id.0, m.project.0, m.workspace.0, identity(&m.root.target)?, m.provider.label(), m.external_id.as_ref().map(NativeId::as_str), m.title, to_record(&m)?, m.active_ms],
    )?;
    title(db, &m)?;
    high(db, m.id.0)
}

fn title(db: &Connection, m: &SessionMeta) -> Result<()> {
    db.execute("DELETE FROM history WHERE rowid=-?", [m.id.0])?;
    db.execute("INSERT INTO history(rowid,text) VALUES(-?,?)", (m.id.0, &m.title))?;
    Ok(())
}
pub(crate) fn metadata(db: &Connection, id: SessionId) -> Result<SessionMeta> {
    revision(db, id)?;
    from_record(&db.prepare_cached("SELECT meta FROM sessions WHERE id=?")?.query_row([id.0], |r| r.get::<_, Vec<u8>>(0))?)
}
pub fn fork(db: &Connection, parent: SessionId, child: SessionMeta) -> Result<()> {
    let source = metadata(db, parent)?;
    let mut settings = source.settings.clone();
    if child.history.branch.is_some() && matches!(settings.permissions, syntra_core::command::PermissionMode::Full | syntra_core::command::PermissionMode::AcceptEdits) {
        settings.permissions = syntra_core::command::PermissionMode::Ask;
    }
    if source.external_id.is_none()
        || source.external_id != child.history.forked_from
        || child.external_id.is_some()
        || source.root != child.root
        || source.project != child.project
        || source.workspace != child.workspace
        || source.provider != child.provider
        || source.history.login != child.history.login
        || source.history.account != child.history.account
        || source.history.issue.is_some()
        || source.facts != child.facts
        || settings != child.settings
        || source.archived
    {
        return Err(Error::InvalidPatch);
    }
    create(db, child)
}
pub fn bind(db: &Connection, id: SessionId, external: NativeId, facts: Option<TargetFacts>) -> Result<()> {
    let mut m = metadata(db, id)?;
    if m.external_id.as_ref().is_some_and(|key| key != &external) {
        return Err(Error::AlreadyBound);
    }
    if let Some(facts) = facts {
        contact(db, &m.root.target, &facts)?;
        m.facts.get_or_insert_with(|| Arc::new(facts));
    }
    m.external_id = Some(external.clone());
    db.execute("UPDATE sessions SET external_id=?,meta=? WHERE id=?", (external.as_str(), to_record(&m)?, id.0))?;
    Ok(())
}
pub fn edit(db: &Connection, id: SessionId, edit: SessionEdit) -> Result<()> {
    let mut m = metadata(db, id)?;
    match edit {
        SessionEdit::Queue(edit) => return queue::edit(db, &m, edit),
        SessionEdit::SuggestedTitle(_) if m.titled_by_user => return Ok(()),
        SessionEdit::SuggestedTitle(s) => {
            m.title = s;
            title(db, &m)?
        }
        SessionEdit::Title(s) => {
            m.title = s;
            m.titled_by_user = true;
            title(db, &m)?
        }
        SessionEdit::Pinned(b) => m.pinned = b,
        SessionEdit::Archived(b) => m.archived = b,
        SessionEdit::Settings(s) => m.settings = s,
    }
    db.execute("UPDATE sessions SET title=?,meta=? WHERE id=?", (&m.title, to_record(&m)?, id.0))?;
    Ok(())
}

pub fn draft(db: &Connection, id: SessionId, d: Draft, clear: bool) -> Result<()> {
    revision(db, id)?;
    let sql = if clear {
        "INSERT INTO drafts VALUES(?,?,?) ON CONFLICT(session) DO UPDATE SET revision=excluded.revision,data=excluded.data WHERE drafts.revision<=excluded.revision"
    } else {
        "INSERT INTO drafts VALUES(?,?,?) ON CONFLICT(session) DO UPDATE SET revision=excluded.revision,data=excluded.data WHERE drafts.revision<excluded.revision"
    };
    if db.execute(sql, (id.0, d.revision, to_record(&d)?))? != 0 {
        trash::remember(db, id, &d.attachments)?;
    }
    Ok(())
}
pub fn view(db: &Connection, id: SessionId, at: u64, v: ViewState) -> Result<()> {
    let current = revision(db, id)?;
    if at > current {
        return Err(Error::Revision { session: id, expected: current, from: at });
    }
    db.execute("INSERT INTO views VALUES(?,?,?) ON CONFLICT(session) DO UPDATE SET revision=excluded.revision,data=excluded.data WHERE views.revision<=excluded.revision", (id.0, at, to_record(&v)?))?;
    Ok(())
}

fn tab(t: &Tab) -> u64 {
    t.id.0.max(t.session.map_or(0, |s| s.0))
}
fn highest(n: &Node) -> u64 {
    match n {
        Node::Pane(p) => p.tabs.iter().map(tab).fold(p.id.0, u64::max),
        Node::Split(s) => s.children.iter().map(highest).max().unwrap_or_default(),
    }
}
pub fn layout(db: &Connection, window: WindowId, l: Layout) -> Result<()> {
    let id = l.closed().iter().map(|c| c.pane.0.max(tab(&c.tab))).fold(window.0.max(highest(l.root())), u64::max);
    high(db, id)?;
    db.execute("INSERT INTO layouts VALUES(?,?) ON CONFLICT(window) DO UPDATE SET data=excluded.data", (window.0, to_record(&l)?))?;
    Ok(())
}

fn optional(db: &Connection, sql: &str, id: u64) -> Result<Option<Vec<u8>>> {
    Ok(db.prepare_cached(sql)?.query_row([id], |r| r.get(0)).optional()?)
}
fn replaceable<T: DeserializeOwned + Default>(data: Option<Vec<u8>>) -> T {
    data.and_then(|bytes| from_record(&bytes).ok()).unwrap_or_default()
}

pub fn load(db: &Connection, id: SessionId) -> Result<StoredSession> {
    let revision = revision(db, id)?;
    let mut meta = metadata(db, id)?;
    let (active, interrupted) = db.prepare_cached("SELECT active_ms,interrupted FROM sessions WHERE id=?")?.query_row([id.0], |r| Ok((r.get(0)?, r.get(1)?)))?;
    meta.active_ms = active;
    let mut blocks = 0;
    let mut streams = Vec::new();
    let mut stmt = db.prepare_cached("SELECT stream,next FROM streams WHERE session=?")?;
    let mut rows = stmt.query([id.0])?;
    while let Some(row) = rows.next()? {
        match decode(&row.get::<_, Vec<u8>>(0)?)? {
            Scope::Foreground => blocks = row.get(1)?,
            Scope::Worker(w) => streams.push((w, row.get(1)?)),
        }
    }
    let mut draft: Draft = optional(db, "SELECT data FROM drafts WHERE session=?", id.0)?.as_deref().map(from_record).transpose()?.unwrap_or_default();
    draft.queued = queue::load(db, id)?;
    draft.queued_edit = queue::load_edit(db, id)?;
    Ok(StoredSession {
        failure: optional(db, "SELECT data FROM session_failures WHERE session=?", id.0)?.as_deref().map(decode).transpose()?,
        meta,
        revision,
        blocks,
        streams,
        workers: optional(db, "SELECT data FROM workers WHERE session=?", id.0)?.as_deref().map(decode).transpose()?.unwrap_or_default(),
        draft,
        view: replaceable(optional(db, "SELECT data FROM views WHERE session=?", id.0)?),
        interrupted,
    })
}
pub fn snapshot(db: &Connection) -> Result<Snapshot> {
    let mut out = Snapshot { settings: replaceable(optional(db, "SELECT data FROM settings WHERE id=?", 1)?), quota: replaceable(optional(db, "SELECT data FROM quota_observations WHERE id=?", 1)?), ..Snapshot::default() };
    let mut stmt = db.prepare("SELECT id,name,collapsed,archived,ordinal,icon_revision,EXISTS(SELECT 1 FROM icons WHERE project=projects.id) FROM projects WHERE id NOT IN removed_projects AND ordinal != -9223372036854775808 ORDER BY ordinal,id")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let id = ProjectId(row.get(0)?);
        let mut workspaces = Vec::new();
        let mut roots = db.prepare_cached("SELECT id,root FROM workspaces WHERE project=? ORDER BY id")?;
        let mut ws = roots.query([id.0])?;
        while let Some(w) = ws.next()? {
            workspaces.push(Workspace { id: syntra_core::ids::WorkspaceId(w.get(0)?), root: decode(&w.get::<_, Vec<u8>>(1)?)? });
        }
        out.projects.push(Project { id, name: row.get(1)?, collapsed: row.get(2)?, archived: row.get(3)?, order: row.get(4)?, icon_revision: row.get(5)?, has_icon: row.get(6)?, workspaces });
    }
    let mut live = std::collections::HashSet::new();
    for row in db.prepare("SELECT id FROM sessions WHERE deleted_ms IS NULL ORDER BY active_ms DESC,id")?.query_map([], |r| r.get(0))? {
        let id = SessionId(row?);
        live.insert(id);
        out.sessions.push(load(db, id)?);
    }
    for row in db.prepare("SELECT window,data FROM layouts")?.query_map([], |r| Ok((WindowId(r.get(0)?), r.get::<_, Vec<u8>>(1)?)))? {
        let (w, data) = row?;
        if let Some(layout) = from_record(&data).ok().and_then(|layout| Layout::restore(layout, |s| live.contains(&s)).ok()) {
            out.layouts.push((w, layout));
        }
    }
    for row in db.prepare("SELECT target,facts FROM targets")?.query_map([], |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Vec<u8>>(1)?)))? {
        let (target, facts) = row?;
        out.targets.push((decode(&target)?, decode(&facts)?));
    }
    Ok(out)
}

pub fn history(db: &Connection, meta: SessionMeta, expected: Option<NativeId>) -> Result<()> {
    let mut m = metadata(db, meta.id)?;
    if m.external_id != expected || m.provider != meta.provider || meta.root != m.root || m.history.login != meta.history.login || m.history.forked_from != meta.history.forked_from || m.history.branch != meta.history.branch || m.history.source != meta.history.source {
        return Err(Error::AlreadyBound);
    }
    if let Some(facts) = meta.facts {
        m.root.target.accepts(m.facts.as_deref(), &facts).map_err(|_| Error::AlreadyBound)?;
        contact(db, &m.root.target, &facts)?;
        m.facts = Some(facts);
    }
    m.external_id = meta.external_id;
    m.history = meta.history;
    db.execute("UPDATE sessions SET external_id=?,meta=? WHERE id=?", (m.external_id.as_ref().map(NativeId::as_str), to_record(&m)?, m.id.0))?;
    Ok(())
}
