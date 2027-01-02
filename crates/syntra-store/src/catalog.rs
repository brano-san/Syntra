use crate::*;
use syntra_core::{
    ids::{NativeId, ProjectId, WindowId},
    layout::{Layout, Node, Tab},
    target::{Target, TargetFacts, TargetPath},
    event::Scope,
};
use rusqlite::params;
use syntra_core::quota::{Interruption, QuotaCache, QuotaEntry};

fn identity(target: &Target) -> Result<Vec<u8>> {
    match target {
        Target::Local => Ok(vec![]),
        Target::Wsl(w) => encode(&(&w.registration, &w.user)),
    }
}
pub fn contact(db: &Connection, target: &Target, facts: &TargetFacts) -> Result<()> {
    let key = identity(target)?;
    let mut statement = db.prepare_cached("SELECT identity,target,facts FROM targets WHERE identity=?")?;
    let mut rows = statement.query([&key])?;
    let row = rows.next()?;
    let bound = row.map(|r| r.get_ref(2)).transpose()?.and_then(|value| value.as_blob().ok()).and_then(|data| decode::<TargetFacts>(data).ok());
    target.accepts(bound.as_ref(), facts).map_err(Error::TargetMismatch)?;
    if let Some(row) = row {
        let stored = row.get_ref(1)?.as_blob().ok().and_then(|data| decode::<Target>(data).ok());
        if bound.is_none() || stored.is_none() {
            schema::preserve_catalog(db, row, "CREATE TABLE targets AS SELECT ? AS identity, ? AS target, ? AS facts")?;
        }
    }
    drop(rows);
    db.execute("INSERT INTO targets VALUES(?,?,?) ON CONFLICT(identity) DO UPDATE SET target=excluded.target,facts=excluded.facts", (&key, encode(target)?, encode(bound.as_ref().unwrap_or(facts))?))?;
    Ok(())
}

pub fn preserve_project(db: &Connection, id: ProjectId, order_only: bool) -> Result<()> {
    let mut statement = db.prepare_cached("SELECT id,name,collapsed,archived,ordinal,icon_revision FROM projects WHERE id=?")?;
    let mut rows = statement.query([id.0])?;
    let Some(row) = rows.next()? else { return Ok(()) };
    let bad_order = row.get_ref(4)?.as_i64().is_err();
    if bad_order || !order_only && (row.get_ref(1)?.as_str().is_err() || row.get_ref(2)?.as_i64().is_err() || row.get_ref(3)?.as_i64().is_err()) {
        schema::preserve_catalog(db, row, "CREATE TABLE projects AS SELECT ? AS id, ? AS name, ? AS collapsed, ? AS archived, ? AS ordinal, ? AS icon_revision")?;
    }
    Ok(())
}

pub fn project(db: &Connection, p: Project, new: bool) -> Result<()> {
    if !new {
        preserve_project(db, p.id, false)?;
    }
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
            .exists(params![identity(&m.root.target)?, storage_provider(m.provider), source.session.as_str(), source.profile, m.history.import_stamp.as_ref().is_some_and(|s| s.recovered)])?;
        if duplicate {
            return Err(Error::AlreadyBound);
        }
    }
    let project = (!m.projectless()).then_some(m.project.0);
    if !inherited && m.history.review.is_none() {
        if let Some(id) = project {
            if m.history.source.is_some() && !db.prepare_cached("SELECT 1 FROM projects WHERE id=? AND NOT archived")?.exists([id])? {
                return Err(Error::Missing);
            }
            let root = db.query_row("SELECT root FROM workspaces WHERE id=? AND project=? AND project NOT IN removed_projects", (m.workspace.0, id), |r| r.get::<_, Vec<u8>>(0)).optional()?.ok_or(Error::Missing)?;
            if decode::<TargetPath>(&root)? != m.root {
                return Err(Error::AlreadyBound);
            }
        } else {
            let detached = m.project.0 == 0 && m.root.path.is_empty() && m.history.source.is_some() && m.history.import_stamp.is_some() && m.external_id.is_none();
            if !detached && !m.isolated_root() || db.prepare_cached("SELECT 1 FROM workspaces WHERE id=?")?.exists([m.workspace.0])? {
                return Err(Error::AlreadyBound);
            }
        }
    }
    if let Some(facts) = m.facts.as_ref() {
        contact(db, &m.root.target, facts)?
    }
    db.execute(
        "INSERT INTO sessions(id,project,workspace,target,provider,external_id,title,meta,active_ms,position) VALUES(?,?,?,?,?,?,?,?,?,(SELECT coalesce(max(position),0)+1 FROM sessions WHERE project IS ?2 AND deleted_ms IS NULL))",
        params![m.id.0, project, m.workspace.0, identity(&m.root.target)?, storage_provider(m.provider), m.external_id.as_ref().map(NativeId::as_str), m.title, to_record(&m)?, m.active_ms],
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
    if child.history.branch.is_some() && matches!(settings.permissions, syntra_core::command::PermissionMode::Full | syntra_core::command::PermissionMode::Auto | syntra_core::command::PermissionMode::AcceptEdits) {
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
        m.root.target.accepts(m.facts.as_deref(), &facts).map_err(Error::TargetMismatch)?;
        contact(db, &m.root.target, &facts)?;
        m.facts.get_or_insert_with(|| Arc::new(facts));
    }
    m.bind_external(external.clone());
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    automatic_model: Option<bool>,
}

pub fn draft(db: &Connection, id: SessionId, d: Draft, clear: bool) -> Result<()> {
    revision(db, id)?;
    let sql = if clear {
        "INSERT INTO drafts VALUES(?,?,?) ON CONFLICT(session) DO UPDATE SET revision=excluded.revision,data=excluded.data WHERE drafts.revision<=excluded.revision"
    } else {
        "INSERT INTO drafts VALUES(?,?,?) ON CONFLICT(session) DO UPDATE SET revision=excluded.revision,data=excluded.data WHERE drafts.revision<excluded.revision"
    };
    if db.execute(sql, (id.0, d.revision, to_record(&StoredDraft { draft: &d, requires_fresh_context: d.requires_fresh_context, automatic_model: d.automatic_model })?))? != 0 {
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
    preserve_json::<Layout>(db, window.0, "SELECT window,data FROM layouts WHERE window=?", "CREATE TABLE layouts AS SELECT ? AS window, ? AS data")?;
    let id = l.closed().iter().map(|c| c.pane.0.max(tab(&c.tab))).fold(window.0.max(highest(l.root())), u64::max);
    high(db, id)?;
    db.execute("INSERT INTO layouts VALUES(?,?) ON CONFLICT(window) DO UPDATE SET data=excluded.data", (window.0, to_record(&l)?))?;
    Ok(())
}

fn preserve_json<T: DeserializeOwned>(db: &Connection, id: u64, query: &str, create: &str) -> Result<()> {
    let mut statement = db.prepare_cached(query)?;
    let mut rows = statement.query([id])?;
    if let Some(row) = rows.next()? {
        if !row.get_ref(1)?.as_blob().is_ok_and(|data| from_record::<T>(data).is_ok()) {
            schema::preserve_catalog(db, row, create)?;
        }
    }
    Ok(())
}

pub fn quota(db: &Connection, quota: QuotaCache) -> Result<()> {
    preserve_json::<QuotaCache>(db, 1, "SELECT id,data FROM quota_observations WHERE id=?", "CREATE TABLE quota_observations AS SELECT ? AS id, ? AS data")?;
    db.execute("INSERT INTO quota_observations VALUES(1,?) ON CONFLICT(id) DO UPDATE SET data=excluded.data", [to_record(&quota)?])?;
    Ok(())
}

fn quota_cache(data: &[u8]) -> Result<(QuotaCache, usize)> {
    if let Ok(quota) = from_record(data) {
        return Ok((quota, 0));
    }
    let mut fields = from_record::<serde_json::Map<String, serde_json::Value>>(data)?;
    let skipped = retain_readable::<QuotaEntry>(&mut fields, "entries") + retain_readable::<Interruption>(&mut fields, "continuations");
    Ok((serde_json::from_value(serde_json::Value::Object(fields))?, skipped))
}

fn retain_readable<T: DeserializeOwned>(fields: &mut serde_json::Map<String, serde_json::Value>, name: &str) -> usize {
    let Some(items) = fields.get_mut(name).and_then(serde_json::Value::as_array_mut) else { return 0 };
    let count = items.len();
    items.retain(|item| T::deserialize(item).is_ok());
    count - items.len()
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
        if !matches!(decode_settings(&data), Ok((_, false))) {
            schema::preserve_settings(db, &data)?;
        }
    }
    Ok(())
}

fn settings(db: &Connection) -> Result<(Settings, bool)> {
    let Some(data) = settings_bytes(db)? else { return Ok((Settings::default(), false)) };
    decode_settings(&data)
}

fn decode_settings(data: &[u8]) -> Result<(Settings, bool)> {
    if let Ok(settings) = from_record(data) {
        return Ok((settings, false));
    }
    let Ok(mut fields) = from_record::<serde_json::Map<String, serde_json::Value>>(data) else {
        return Ok((Settings { model_titles: false, claude_model_titles: false, ..Settings::default() }, true));
    };
    if let Some(agents) = fields.get_mut("acp").and_then(serde_json::Value::as_array_mut) {
        let count = agents.len();
        agents.retain(|agent| agent != "antigravity");
        if agents.len() < count {
            fields.entry("antigravity").or_insert(true.into());
            if let Ok(settings) = serde_json::from_value(serde_json::Value::Object(fields.clone())) {
                return Ok((settings, false));
            }
        }
    }
    for name in ["model_titles", "claude_model_titles"] {
        if let Some(value) = fields.get_mut(name).filter(|value| !value.is_boolean()) {
            *value = false.into();
        }
    }
    fields.retain(|name, value| serde_json::from_value::<Settings>(serde_json::json!({(name): value})).is_ok());
    Ok((serde_json::from_value(serde_json::Value::Object(fields))?, true))
}

pub fn load_draft(db: &Connection, id: SessionId) -> Result<Draft> {
    let StoredDraft { mut draft, requires_fresh_context, automatic_model }: StoredDraft<Draft> = optional(db, "SELECT data FROM drafts WHERE session=?", id.0)?.as_deref().map(from_record).transpose()?.unwrap_or_default();
    draft.requires_fresh_context = requires_fresh_context;
    draft.automatic_model = automatic_model;
    Ok(draft)
}

fn interrupted_opencode(db: &Connection, id: SessionId, external: NativeId) -> Result<Option<syntra_core::records::OpenCodeRecovery>> {
    use syntra_core::transcript::{Body, BlockId, Delivery};
    use syntra_core::records::{OpenCodeRecovery, OpenCodeReply};
    let mut query = db.prepare_cached(
        "SELECT block, revision, at_ms, body FROM blocks
        WHERE session=?1 AND stream=?2 AND kind IN (0,1)
        AND block>=coalesce((SELECT max(next_block) FROM finished_turns WHERE session=?1),0)
        ORDER BY block DESC LIMIT 65",
    )?;
    let mut rows = query.query((id.0, encode(&Scope::Foreground)?))?;
    let mut replies = vec![];
    while let Some(row) = rows.next()? {
        let Ok(data) = row.get_ref(3)?.as_blob() else { return Ok(None) };
        if data.len() > 131072 {
            return Ok(None);
        }
        let Ok(decoded) = crate::blocks::body(data) else { return Ok(None) };
        match decoded {
            Body::User { key, delivery, answers: None, .. } if delivery != Delivery::Rejected => return Ok(Some(OpenCodeRecovery { external, message: key, replies })),
            Body::Assistant { key, complete, summary: None, .. } => replies.push(OpenCodeReply { key, complete, block: BlockId(row.get(0)?), revision: row.get(1)?, at_ms: row.get(2)? }),
            _ => return Ok(None),
        }
    }
    Ok(None)
}

fn qwen_legacy_pair(db: &Connection, id: SessionId) -> Result<Option<[String; 2]>> {
    let mut query = db.prepare_cached("SELECT block,kind,pending FROM blocks WHERE session=? AND stream=? AND kind IN (0,1) ORDER BY block DESC LIMIT 2")?;
    let mut rows = query.query((id.0, encode(&Scope::Foreground)?))?;
    let mut pair = [String::new(), String::new()];
    for kind in [1, 0] {
        let Some(row) = rows.next()? else { return Ok(None) };
        if row.get::<_, usize>(1)? != kind || row.get::<_, bool>(2)? {
            return Ok(None);
        }
        let page = blocks::leaf(db, id, &Scope::Foreground, syntra_core::transcript::BlockId(row.get(0)?), syntra_core::records::Leaf::Text, 0, 16384)?;
        if page.text.trim().is_empty() || page.text.len() as u64 != page.total {
            return Ok(None);
        }
        pair[kind] = page.text.to_string();
    }
    Ok(Some(pair))
}

pub fn load(db: &Connection, id: SessionId) -> Result<StoredSession> {
    let revision = revision(db, id)?;
    let mut meta = metadata(db, id)?;
    if meta.provider == syntra_core::event::ProviderKind::Qwen && meta.external_id.is_some() {
        if meta.history.qwen_native {
            let saved = db.prepare_cached("SELECT data FROM qwen_cursors WHERE session=? AND revision<=?")?.query_row((id.0, revision), |row| row.get::<_, Vec<u8>>(0)).optional()?;
            if let Some(cursor) = saved.and_then(|data| decode::<syntra_core::session::QwenCursor>(&data).ok()).filter(|cursor| Some(&cursor.external) == meta.external_id.as_ref()) {
                std::sync::Arc::make_mut(&mut meta.history).qwen_cursor = Some(std::sync::Arc::new(cursor));
            }
        } else if meta.history.source.is_none() && meta.history.login.is_none() && meta.history.account.is_none() && meta.facts.is_some() {
            let pair = readable(qwen_legacy_pair(db, id))?.flatten();
            std::sync::Arc::make_mut(&mut meta.history).qwen_legacy = pair.map(std::sync::Arc::new);
        }
    }
    let (active, interrupted) = db.prepare_cached("SELECT active_ms,interrupted FROM sessions WHERE id=?")?.query_row([id.0], |r| Ok((r.get(0)?, r.get(1)?)))?;
    meta.active_ms = active;
    if interrupted && meta.provider.is_opencode() && meta.history.source.is_none() {
        if let Some(external) = meta.external_id.clone() {
            Arc::make_mut(&mut meta.history).opencode_recovery = interrupted_opencode(db, id, external)?.map(Arc::new);
        }
    }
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
pub(crate) fn readable<T>(value: Result<T>) -> Result<Option<T>> {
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
    let (quota, skipped) = entry(&mut out, || optional(db, "SELECT data FROM quota_observations WHERE id=?", 1)?.as_deref().map(quota_cache).transpose())?.flatten().unwrap_or_default();
    out.quota = quota;
    out.unreadable_entries += skipped;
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
        let name = readable(row.get(1).map_err(Error::from))?;
        let collapsed = readable(row.get(2).map_err(Error::from))?;
        let archived = readable(row.get(3).map_err(Error::from))?;
        let order = readable(row.get(4).map_err(Error::from))?;
        let icon_revision = readable(row.get(5).map_err(Error::from))?;
        if name.is_none() || collapsed.is_none() || archived.is_none() || order.is_none() || icon_revision.is_none() {
            out.unreadable_entries += 1;
        }
        out.projects.push(Project {
            id,
            name: name.unwrap_or_else(|| format!("#{}", id.0)),
            collapsed: collapsed.unwrap_or_default(),
            archived: archived.unwrap_or_default(),
            order: order.unwrap_or_default(),
            icon_revision: icon_revision.unwrap_or_default(),
            has_icon: row.get(6)?,
            workspaces,
        });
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

pub fn adopts_import(meta: &SessionMeta) -> bool {
    meta.provider == syntra_core::event::ProviderKind::Kimi && meta.external_id.is_some() && meta.history.forked_from.is_none() && meta.external_id.as_ref() == meta.history.source.as_ref().map(|source| &source.session)
}

fn continues_import(saved: &SessionMeta, meta: &SessionMeta) -> bool {
    let source = saved.history.source.as_ref().map(|source| &source.session);
    saved.provider == syntra_core::event::ProviderKind::Kimi && saved.external_id.is_none() && saved.history.forked_from.is_none() && source.is_some() && meta.external_id.is_none() && meta.history.forked_from.as_ref() == source
}

pub fn history(db: &Connection, meta: SessionMeta, expected: Option<NativeId>) -> Result<()> {
    let mut m = metadata(db, meta.id)?;
    if m.external_id != expected
        || m.provider != meta.provider
        || meta.root != m.root
        || m.history.login != meta.history.login
        || m.history.forked_from != meta.history.forked_from && !continues_import(&m, &meta)
        || m.history.branch != meta.history.branch
        || m.history.source != meta.history.source
    {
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

fn storage_provider(provider: syntra_core::event::ProviderKind) -> &'static str {
    if provider == syntra_core::event::ProviderKind::Antigravity {
        "Antigravity CLI"
    } else {
        provider.label()
    }
}
