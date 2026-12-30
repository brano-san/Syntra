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
pub fn migrate_isolated(db: &Connection) -> Result<()> {
    let mut query = db.prepare("SELECT s.meta FROM sessions s JOIN projects p ON p.id=s.project WHERE p.ordinal=? AND p.name='' AND p.archived AND s.project=s.workspace")?;
    let mut rows = query.query([i64::MIN])?;
    while let Some(row) = rows.next()? {
        let Ok(bytes) = row.get_ref(0)?.as_blob() else { continue };
        let Ok(mut m) = from_record::<SessionMeta>(bytes) else { continue };
        if m.projectless() {
            m.project = ProjectId(0);
            db.execute("UPDATE sessions SET project=NULL,meta=? WHERE id=?", (to_record(&m)?, m.id.0))?;
        }
    }
    db.execute("DELETE FROM workspaces WHERE project=id AND project IN (SELECT id FROM projects WHERE ordinal=? AND name='' AND archived) AND NOT EXISTS(SELECT 1 FROM sessions WHERE project=workspaces.project)", [i64::MIN])?;
    db.execute("DELETE FROM projects WHERE ordinal=? AND name='' AND archived AND NOT EXISTS(SELECT 1 FROM workspaces WHERE project=projects.id) AND NOT EXISTS(SELECT 1 FROM sessions WHERE project=projects.id)", [i64::MIN])?;
    Ok(())
}

pub fn place_chat(db: &Connection, placement: syntra_core::records::ChatPlacement) -> Result<()> {
    let mut m = metadata(db, placement.session)?;
    if m.archived {
        return Err(Error::InvalidPatch);
    }
    let project = (placement.project.0 != 0).then_some(placement.project.0);
    if let Some(id) = project {
        if !db.prepare_cached("SELECT 1 FROM projects WHERE id=? AND NOT archived AND id NOT IN removed_projects")?.exists([id])? {
            return Err(Error::Missing);
        }
    }
    let position = if let Some((anchor, after)) = placement.anchor {
        if anchor == m.id || metadata(db, anchor)?.archived {
            return Err(Error::InvalidPatch);
        }
        let pos: i64 = db.query_row("SELECT position FROM sessions WHERE id=? AND project IS ? AND deleted_ms IS NULL", (anchor.0, project), |r| r.get(0)).optional()?.ok_or(Error::Missing)?;
        let at = pos + i64::from(after);
        db.execute("UPDATE sessions SET position=position+1 WHERE project IS ? AND deleted_ms IS NULL AND position>=?", (project, at))?;
        at
    } else {
        db.query_row("SELECT coalesce(max(position),0)+1 FROM sessions WHERE project IS ? AND deleted_ms IS NULL", [project], |r| r.get(0))?
    };
    m.project = placement.project;
    db.execute("UPDATE sessions SET project=?,position=?,meta=? WHERE id=?", (project, position, to_record(&m)?, m.id.0))?;
    Ok(())
}

pub fn create(db: &Connection, m: SessionMeta) -> Result<()> {
    create_bound(db, m, false)
}

fn create_bound(db: &Connection, m: SessionMeta, inherited: bool) -> Result<()> {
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
            .prepare_cached("SELECT 1 FROM sessions WHERE deleted_ms IS NULL AND target=? AND provider=? AND json_valid(CAST(meta AS TEXT)) AND json_extract(CAST(meta AS TEXT),'$.history.source.session')=? AND json_extract(CAST(meta AS TEXT),'$.history.source.profile')=? AND (?=0 OR json_extract(CAST(meta AS TEXT),'$.history.import_stamp.recovered')=1)")?
            .exists(params![identity(&m.root.target)?, m.provider.label(), source.session.as_str(), source.profile, m.history.import_stamp.as_ref().is_some_and(|s| s.recovered)])?;
        if duplicate {
            return Err(Error::AlreadyBound);
        }
    }
    let project = (!m.projectless()).then_some(m.project.0);
    if !inherited && m.history.review.is_none() {
        if let Some(id) = project {
            let root = db.query_row("SELECT root FROM workspaces WHERE id=? AND project=? AND project NOT IN removed_projects", (m.workspace.0, id), |r| r.get::<_, Vec<u8>>(0)).optional()?.ok_or(Error::Missing)?;
            if decode::<TargetPath>(&root)? != m.root {
                return Err(Error::AlreadyBound);
            }
        } else if !m.isolated_root() || db.prepare_cached("SELECT 1 FROM workspaces WHERE id=?")?.exists([m.workspace.0])? {
            return Err(Error::AlreadyBound);
        }
    }
    if let Some(facts) = m.facts.as_ref() {
        contact(db, &m.root.target, facts)?
    }
    db.execute(
        "INSERT INTO sessions(id,project,workspace,target,provider,external_id,title,meta,active_ms,position) VALUES(?,?,?,?,?,?,?,?,?,(SELECT coalesce(max(position),0)+1 FROM sessions WHERE project IS ?2 AND deleted_ms IS NULL))",
        params![m.id.0, project, m.workspace.0, identity(&m.root.target)?, m.provider.label(), m.external_id.as_ref().map(NativeId::as_str), m.title, to_record(&m)?, m.active_ms],
    )?;
    title(db, &m)?;
    high(db, m.id.0)
}

pub fn title(db: &Connection, m: &SessionMeta) -> Result<()> {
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
    create_bound(db, child, true)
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

#[derive(Serialize, serde::Deserialize, Default)]
struct StoredDraft<T> {
    #[serde(flatten)]
    draft: T,
    #[serde(default)]
    requires_fresh_context: bool,
}

pub fn draft(db: &Connection, id: SessionId, d: Draft, clear: bool) -> Result<()> {
    revision(db, id)?;
    let sql = if clear {
        "INSERT INTO drafts VALUES(?,?,?) ON CONFLICT(session) DO UPDATE SET revision=excluded.revision,data=excluded.data WHERE drafts.revision<=excluded.revision"
    } else {
        "INSERT INTO drafts VALUES(?,?,?) ON CONFLICT(session) DO UPDATE SET revision=excluded.revision,data=excluded.data WHERE drafts.revision<excluded.revision"
    };
    if db.execute(sql, (id.0, d.revision, to_record(&StoredDraft { draft: &d, requires_fresh_context: d.requires_fresh_context })?))? != 0 {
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

fn settings_bytes(db: &Connection) -> Result<Option<Vec<u8>>> {
    optional(db, "SELECT CAST(data AS BLOB) FROM settings WHERE id=?", 1)
}

pub fn preserve_settings(db: &Connection) -> Result<()> {
    if let Some(data) = settings_bytes(db)? {
        if from_record::<Settings>(&data).is_err() {
            schema::preserve_settings(db, &data)?;
        }
    }
    Ok(())
}

fn settings(db: &Connection) -> Result<(Settings, bool)> {
    let Some(data) = settings_bytes(db)? else { return Ok((Settings::default(), false)) };
    if let Ok(settings) = from_record(&data) {
        return Ok((settings, false));
    }
    let Ok(mut fields) = from_record::<serde_json::Map<String, serde_json::Value>>(&data) else { return Ok((Settings::default(), true)) };
    fields.retain(|name, value| serde_json::from_value::<Settings>(serde_json::json!({(name): value})).is_ok());
    Ok((serde_json::from_value(serde_json::Value::Object(fields))?, true))
}

pub fn load_draft(db: &Connection, id: SessionId) -> Result<Draft> {
    let StoredDraft { mut draft, requires_fresh_context }: StoredDraft<Draft> = optional(db, "SELECT data FROM drafts WHERE session=?", id.0)?.as_deref().map(from_record).transpose()?.unwrap_or_default();
    draft.requires_fresh_context = requires_fresh_context;
    Ok(draft)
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
    let mut draft = load_draft(db, id)?;
    draft.queued = queue::load(db, id)?;
    draft.queued_edit = queue::load_edit(db, id)?;
    let mut workers: syntra_core::workers::Workers = optional(db, "SELECT data FROM workers WHERE session=?", id.0)?.as_deref().map(decode).transpose()?.unwrap_or_default();
    if meta.provider == syntra_core::event::ProviderKind::Claude {
        workers.reconcile_placeholders();
    }
    Ok(StoredSession {
        failure: optional(db, "SELECT data FROM session_failures WHERE session=?", id.0)?.as_deref().map(decode).transpose()?,
        meta,
        revision,
        blocks,
        streams,
        workers,
        draft,
        view: replaceable(optional(db, "SELECT data FROM views WHERE session=?", id.0)?),
        interrupted,
    })
}
fn readable<T>(value: Result<T>) -> Result<Option<T>> {
    match value {
        Ok(record) => Ok(Some(record)),
        Err(Error::Record(_) | Error::Codec(_) | Error::InvalidData | Error::TooLarge | Error::Layout(_)) => Ok(None),
        Err(Error::Database(e)) if matches!(&*e, rusqlite::Error::InvalidColumnType(..) | rusqlite::Error::IntegralValueOutOfRange(..) | rusqlite::Error::FromSqlConversionFailure(..)) => Ok(None),
        Err(error) => Err(error),
    }
}

fn entry<T>(snapshot: &mut Snapshot, read: impl FnOnce() -> Result<T>) -> Result<Option<T>> {
    let value = readable(read())?;
    snapshot.unreadable_entries += usize::from(value.is_none());
    Ok(value)
}

pub fn snapshot(db: &Connection) -> Result<Snapshot> {
    let (settings, recovered_settings) = settings(db)?;
    let mut out = Snapshot { settings, recovered_settings, ..Snapshot::default() };
    out.quota = entry(&mut out, || optional(db, "SELECT data FROM quota_observations WHERE id=?", 1)?.as_deref().map(from_record).transpose())?.flatten().unwrap_or_default();
    let mut workspaces = std::collections::HashMap::<ProjectId, Vec<Workspace>>::new();
    let mut roots = db.prepare("SELECT w.project,w.id,w.root FROM workspaces w JOIN projects p ON p.id=w.project WHERE p.id NOT IN removed_projects AND p.ordinal != -9223372036854775808 ORDER BY w.id")?;
    let mut ws = roots.query([])?;
    while let Some(w) = ws.next()? {
        if let Some((project, workspace)) = entry(&mut out, || Ok((ProjectId(w.get(0)?), Workspace { id: syntra_core::ids::WorkspaceId(w.get(1)?), root: decode(&w.get::<_, Vec<u8>>(2)?)? })))? {
            workspaces.entry(project).or_default().push(workspace);
        }
    }
    let mut stmt = db.prepare("SELECT id,name,collapsed,archived,ordinal,icon_revision,EXISTS(SELECT 1 FROM icons WHERE project=projects.id) FROM projects WHERE id NOT IN removed_projects AND ordinal != -9223372036854775808 ORDER BY ordinal,id")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let Some(id) = entry(&mut out, || Ok(ProjectId(row.get(0)?)))? else { continue };
        let workspaces = workspaces.remove(&id).unwrap_or_default();
        let name = entry(&mut out, || Ok(row.get(1)?))?.unwrap_or_else(|| format!("#{}", id.0));
        let (collapsed, archived, order, icon_revision) = entry(&mut out, || Ok((row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?)))?.unwrap_or_default();
        out.projects.push(Project { id, name, collapsed, archived, order, icon_revision, has_icon: row.get(6)?, workspaces });
    }
    let mut live = std::collections::HashSet::new();
    for row in db.prepare("SELECT id FROM sessions WHERE deleted_ms IS NULL ORDER BY position,id")?.query_map([], |r| r.get(0))? {
        let id = SessionId(row?);
        if let Some(session) = readable(load(db, id))?.filter(|session| session.meta.id == id) {
            live.insert(id);
            out.sessions.push(session);
        } else {
            out.unreadable_sessions.push(id);
        }
    }
    let mut layouts = db.prepare("SELECT window,data FROM layouts")?;
    let mut rows = layouts.query([])?;
    while let Some(row) = rows.next()? {
        if let Some(layout) = entry(&mut out, || {
            let layout = Layout::restore(from_record(&row.get::<_, Vec<u8>>(1)?)?, |s| live.contains(&s)).map_err(Error::Layout)?;
            Ok((WindowId(row.get(0)?), layout))
        })? {
            out.layouts.push(layout);
        }
    }
    let mut targets = db.prepare("SELECT target,facts FROM targets")?;
    let mut rows = targets.query([])?;
    while let Some(row) = rows.next()? {
        if let Some(target) = entry(&mut out, || Ok((decode(&row.get::<_, Vec<u8>>(0)?)?, decode(&row.get::<_, Vec<u8>>(1)?)?)))? {
            out.targets.push(target);
        }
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
