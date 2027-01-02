use crate::*;
use syntra_core::{
    ids::{NativeId, ProjectId, WindowId},
    session::Batch,
    layout::Layout,
    target::{Target, TargetFacts},
    transcript::BlockId,
    event::Scope,
    quota::QuotaCache,
};
use crossbeam_channel::{bounded, Receiver, RecvTimeoutError, Sender, TrySendError, select_biased};
use std::{
    path::Path,
    ops::{Deref, Range},
    sync::{
        Mutex, Weak,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
    collections::HashMap,
};

static TRANSACTIONS: AtomicUsize = AtomicUsize::new(0);
static PEAK_BYTES: AtomicUsize = AtomicUsize::new(0);

pub fn write_stats() -> (usize, usize) {
    (TRANSACTIONS.load(Ordering::Relaxed), PEAK_BYTES.load(Ordering::Relaxed))
}

const WRITE_BUDGET: usize = 32 << 20;
const WINDOW: Duration = Duration::from_millis(250);
const CAPACITY: usize = 256;

#[must_use]
pub struct Ticket<T> {
    pub result: Receiver<Result<T>>,
    cancelled: Weak<AtomicBool>,
}
impl<T> Ticket<T> {
    pub fn wait(self) -> Result<T> {
        self.result.recv().map_err(|_| Error::Closed)?
    }
    pub fn cancel(&self) -> bool {
        if let Some(flag) = self.cancelled.upgrade() {
            flag.store(true, Ordering::Release);
            true
        } else {
            false
        }
    }
}
fn reply<T>() -> (Sender<Result<T>>, Ticket<T>) {
    let (sender, result) = bounded(1);
    (sender, Ticket { result, cancelled: Weak::new() })
}
fn enqueue<T>(tx: &Sender<T>, value: T) -> Result<()> {
    tx.try_send(value).map_err(|err| match err {
        TrySendError::Full(_) => Error::Busy,
        TrySendError::Disconnected(_) => Error::Closed,
    })
}
type Action = Box<dyn FnOnce(&Connection) -> Result<()> + Send>;
type Ack = Box<dyn FnMut(SessionId, u64) + Send>;
struct Write {
    batches: Vec<Batch>,
    ack: Ack,
    done: Sender<Result<()>>,
    bytes: usize,
    draft: Option<u64>,
    rejected: Option<Error>,
    buffered: bool,
}
#[derive(Clone, Debug)]
pub enum DecisionStep {
    Accepted { action: NativeId, resolution: syntra_core::event::ApprovalResolution },
    Written,
    Withdrawn,
}

#[derive(Clone, Debug)]
pub struct Decision {
    pub run: NativeId,
    pub session: SessionId,
    pub id: syntra_core::ids::ApprovalId,
    pub step: DecisionStep,
}

enum Command {
    Write(Write),
    Action(Action, Sender<Result<()>>, bool),
    Flush(Sender<Result<()>>),
}
pub struct Store {
    pub highest_id: u64,
    writer: Option<Arc<Sender<Command>>>,
    bytes: Arc<AtomicUsize>,
    reader: Reads,
    stop: Sender<()>,
    read_thread: Option<JoinHandle<()>>,
    write_thread: Option<JoinHandle<()>>,
}
impl Deref for Store {
    type Target = Reads;
    fn deref(&self) -> &Self::Target {
        &self.reader
    }
}
impl Drop for Store {
    fn drop(&mut self) {
        let _ = self.stop.try_send(());
        let join = |t: JoinHandle<()>| {
            if t.thread().id() != thread::current().id() {
                let _ = t.join();
            }
        };
        if let Some(read) = self.read_thread.take() {
            join(read);
        }
        self.writer.take();
        if let Some(write) = self.write_thread.take() {
            join(write);
        }
    }
}

impl Store {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        Self::open_locked(path.to_owned(), Arc::new(schema::lock(path)?))
    }

    pub fn open_catalog(path: &Path) -> Result<(Self, Snapshot)> {
        let lock = Arc::new(schema::lock(path)?);
        let store = Self::open_locked(path.to_owned(), lock.clone())?;
        match store.snapshot().and_then(Ticket::wait) {
            Ok(snapshot) => Ok((store, snapshot)),
            Err(error) => {
                drop(store);
                Err(schema::recover(path, error))
            }
        }
    }

    fn open_locked(path: PathBuf, lock: Arc<std::fs::File>) -> Result<Self> {
        let (writer, input) = bounded(CAPACITY);
        let bytes = Arc::<AtomicUsize>::default();
        let pending = bytes.clone();
        let (ready, opened) = reply();
        let file = path.clone();
        let held = lock.clone();
        let write = thread::Builder::new().name("store".into()).spawn(move || {
            let _guard = held;
            match schema::writer(&file)
                .and_then(|(db, highest)| {
                    let trash = trash::Trash::found(&db)?;
                    Ok((db, highest, trash))
                })
                .map_err(|error| schema::recover(&file, error))
            {
                Ok((mut db, highest, trash)) => {
                    if ready.send(Ok(highest)).is_ok() {
                        write_loop(&mut db, input, pending, trash);
                        match db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get::<_, bool>(0)) {
                            Ok(false) => {}
                            Ok(true) => eprintln!("Syntra: history checkpoint busy"),
                            Err(error) => eprintln!("Syntra: history checkpoint failed: {error}"),
                        }
                    }
                }
                Err(e) => {
                    let _ = ready.send(Err(e));
                }
            }
        })?;
        let highest_id = match opened.wait() {
            Ok(id) => id,
            Err(error) => {
                let _ = write.join();
                return Err(error);
            }
        };
        syntra_core::ids::allocate_above(highest_id);
        let (screen, front) = bounded(64);
        let (background, back) = bounded(32);
        let (stop, shutdown) = bounded(1);
        let (ready, opened) = reply();
        let stats_path = Arc::new(path.clone());
        let read = thread::Builder::new().name("store-read".into()).spawn(move || {
            let _guard = lock;
            match schema::reader(&path) {
                Ok(db) => {
                    if ready.send(Ok(())).is_ok() {
                        read_loop(db, front, back, shutdown)
                    }
                }
                Err(e) => {
                    let _ = ready.send(Err(e));
                }
            }
        });
        let read = match read {
            Ok(thread) => thread,
            Err(error) => {
                drop(writer);
                let _ = write.join();
                return Err(error.into());
            }
        };
        if let Err(error) = opened.wait() {
            drop(writer);
            let _ = read.join();
            let _ = write.join();
            return Err(error);
        }
        let writer = Arc::new(writer);
        let reader = Reads { stats_path, actions: Arc::downgrade(&writer), screen, background, view: None, active: Arc::default() };
        Ok(Self { highest_id, writer: Some(writer), reader, stop, bytes, read_thread: Some(read), write_thread: Some(write) })
    }
    fn send(&self, c: Command) -> Result<()> {
        enqueue(self.writer.as_ref().ok_or(Error::Closed)?, c)
    }
    fn action(&self, apply: impl FnOnce(&Connection) -> Result<()> + Send + 'static) -> Result<Ticket<()>> {
        self.transaction(false, apply)
    }
    fn transaction(&self, durable: bool, apply: impl FnOnce(&Connection) -> Result<()> + Send + 'static) -> Result<Ticket<()>> {
        let (tx, t) = reply();
        self.send(Command::Action(Box::new(apply), tx, durable))?;
        Ok(t)
    }
    pub fn decision(&self, decision: Decision) -> Result<Ticket<()>> {
        use syntra_core::event::ApprovalResolution;
        self.transaction(true, move |db| {
            let Decision { run, session, id, step } = decision;
            let key = (run.as_str(), session.0, id.connection.0, id.serial);
            match step {
                DecisionStep::Accepted { action, resolution } => {
                    let choice = match resolution {
                        ApprovalResolution::Allowed => 1,
                        ApprovalResolution::Denied => 2,
                        ApprovalResolution::Answered => 3,
                        ApprovalResolution::Withdrawn => return Err(Error::InvalidData),
                    };
                    if db.execute("INSERT INTO approval_receipts(run,session,connection,serial,action,decision) VALUES(?,?,?,?,?,?) ON CONFLICT DO NOTHING", (key.0, key.1, key.2, key.3, action.as_str(), choice))? != 1 {
                        return Err(Error::DuplicateMessage);
                    }
                    db.execute("DELETE FROM approval_receipts WHERE rowid <= (SELECT rowid FROM approval_receipts ORDER BY rowid DESC LIMIT 1 OFFSET 2048)", [])?;
                }
                DecisionStep::Written | DecisionStep::Withdrawn => {
                    let stage = if matches!(step, DecisionStep::Written) { 1 } else { 2 };
                    if db.execute("UPDATE approval_receipts SET stage=?5 WHERE run=?1 AND session=?2 AND connection=?3 AND serial=?4 AND stage=0", (key.0, key.1, key.2, key.3, stage))? != 1 {
                        return Err(Error::Missing);
                    }
                }
            }
            Ok(())
        })
    }

    pub fn pending_bytes(&self) -> usize {
        self.bytes.load(Ordering::Acquire)
    }
    pub fn commit(&self, batches: Vec<Batch>, done: impl FnMut(SessionId, u64) + Send + 'static) -> Result<Ticket<()>> {
        self.write(batches, None, Box::new(done), false)
    }
    pub fn commit_buffered(&self, batches: Vec<Batch>) -> Result<Ticket<()>> {
        self.write(batches, None, Box::new(|_, _| {}), true)
    }
    pub fn submit(&self, batch: Batch, draft_revision: u64) -> Result<Ticket<()>> {
        self.submit_with(batch, draft_revision, |_, _| {})
    }
    pub fn submit_with(&self, batch: Batch, draft_revision: u64, done: impl FnMut(SessionId, u64) + Send + 'static) -> Result<Ticket<()>> {
        if blocks::queued(&batch).is_none() {
            return Err(Error::InvalidPatch);
        }
        self.write(vec![batch], Some(draft_revision), Box::new(done), true)
    }
    fn write(&self, batches: Vec<Batch>, draft: Option<u64>, ack: Ack, buffered: bool) -> Result<Ticket<()>> {
        let bytes = batches.iter().map(|b| b.weight() + size_of::<Batch>()).sum::<usize>();
        let mut held = self.bytes.load(Ordering::Acquire);
        loop {
            if held != 0 && held.saturating_add(bytes) > WRITE_BUDGET {
                return Err(Error::Busy);
            }
            match self.bytes.compare_exchange_weak(held, held.saturating_add(bytes), Ordering::AcqRel, Ordering::Acquire) {
                Ok(_) => {
                    PEAK_BYTES.fetch_max(held.saturating_add(bytes), Ordering::Relaxed);
                    break;
                }
                Err(actual) => held = actual,
            }
        }
        let (done, t) = reply();
        if let Err(e) = self.send(Command::Write(Write { batches, bytes, ack, done, draft, buffered, rejected: None })) {
            self.bytes.fetch_sub(bytes, Ordering::AcqRel);
            return Err(e);
        }
        Ok(t)
    }
    pub fn request_flush(&self) -> Result<Ticket<()>> {
        let (tx, t) = reply();
        self.send(Command::Flush(tx))?;
        Ok(t)
    }
    pub fn flush(&self) -> Result<()> {
        let (tx, t) = reply();
        self.writer.as_ref().ok_or(Error::Closed)?.send(Command::Flush(tx)).map_err(|_| Error::Closed)?;
        t.wait()
    }
    pub fn create_project(&self, p: Project) -> Result<Ticket<()>> {
        self.action(move |db| catalog::project(db, p, true))
    }
    pub fn edit_project(&self, p: Project) -> Result<Ticket<()>> {
        self.action(move |db| catalog::project(db, p, false))
    }
    pub fn place_chat(&self, placement: syntra_core::records::ChatPlacement) -> Result<Ticket<()>> {
        self.transaction(true, move |db| catalog::place_chat(db, placement))
    }
    pub fn order_projects(&self, ids: Vec<ProjectId>) -> Result<Ticket<()>> {
        self.transaction(true, move |db| {
            let mut statement = db.prepare_cached("UPDATE projects SET ordinal=? WHERE id=?")?;
            for (index, id) in ids.iter().enumerate() {
                catalog::preserve_project(db, *id, true)?;
                if statement.execute((index as i64 + 1, id.0))? == 0 {
                    return Err(Error::Missing);
                }
            }
            Ok(())
        })
    }
    pub fn add_workspace(&self, p: ProjectId, w: Workspace) -> Result<Ticket<()>> {
        self.action(move |db| catalog::workspace(db, p, w))
    }
    pub fn delete_project(&self, p: ProjectId) -> Result<Ticket<()>> {
        self.transaction(true, move |db| {
            if db.prepare_cached("SELECT 1 FROM sessions WHERE project=?1 AND deleted_ms IS NOT NULL AND NOT EXISTS(SELECT 1 FROM sessions WHERE project=?1 AND deleted_ms IS NULL)")?.exists([p.0])? {
                db.execute("INSERT INTO removed_projects VALUES(?)", [p.0])?;
                db.execute("DELETE FROM icons WHERE project=?", [p.0])?;
                return Ok(());
            }
            if db.execute("DELETE FROM projects WHERE id=?", [p.0])? == 0 {
                return Err(Error::Missing);
            }
            Ok(())
        })
    }
    pub fn register_local_paste(&self, path: PathBuf) -> Result<Ticket<()>> {
        self.transaction(true, move |db| trash::register(db, &path))
    }
    pub fn set_icon(&self, p: ProjectId, revision: u32, bytes: Option<Vec<u8>>) -> Result<Ticket<()>> {
        self.set_icon_source(p, revision, bytes, None)
    }
    pub fn set_icon_source(&self, p: ProjectId, revision: u32, bytes: Option<Vec<u8>>, source: Option<Vec<u8>>) -> Result<Ticket<()>> {
        if bytes.as_ref().is_some_and(|b| b.len() > PAGE_LIMIT) || source.as_ref().is_some_and(|b| b.len() > 128 << 10) {
            return Err(Error::TooLarge);
        }
        self.action(move |db| catalog::set_icon(db, p, revision, bytes, source))
    }
    pub fn create_session(&self, m: SessionMeta) -> Result<Ticket<()>> {
        self.action(move |db| catalog::create(db, m))
    }
    pub fn save_image(&self, session: SessionId, key: NativeId, data: std::result::Result<ImageData, String>) -> Result<Ticket<()>> {
        self.transaction(true, move |db| images::save(db, session, &key, data))
    }
    pub fn cache_image_preview(&self, session: SessionId, key: NativeId, preview: ImagePreview) -> Result<Ticket<()>> {
        if preview.bytes.len() > PAGE_LIMIT {
            return Err(Error::TooLarge);
        }
        self.action(move |db| {
            revision(db, session)?;
            db.prepare_cached("UPDATE image_blobs SET preview=?,width=?,height=? WHERE preview IS NULL AND digest=(SELECT digest FROM session_images WHERE session=? AND image=?)")?.execute((
                preview.bytes,
                preview.original_size.0,
                preview.original_size.1,
                session.0,
                key.as_str(),
            ))?;
            Ok(())
        })
    }
    pub fn fork_session(&self, parent: SessionId, meta: SessionMeta, blocks: u32, draft: Draft) -> Result<Ticket<()>> {
        self.transaction(true, move |db| {
            let id = meta.id;
            let branch = meta.history.branch.clone();
            catalog::fork(db, parent, meta)?;
            if let Some(point) = branch {
                blocks::turns::copy(db, parent, id, blocks, &point)?;
            } else {
                blocks::fork(db, parent, id, blocks)?;
            }
            catalog::draft(db, id, draft, false)
        })
    }
    pub fn import_session(&self, meta: SessionMeta, batches: Vec<Batch>) -> Result<Ticket<()>> {
        self.transaction(true, move |db| {
            let mut through = 0;
            let workers = batches.iter().rev().flat_map(|b| b.changes.iter().rev()).find_map(|change| match change {
                syntra_core::session::Change::Workers(w) if meta.history.import_stamp.as_ref().is_some_and(|s| s.grouped) => Some(w),
                _ => None,
            });
            for batch in &batches {
                if batch.session != meta.id || batch.from != through || batch.through <= through {
                    return Err(Error::InvalidPatch);
                }
                if !batch.changes.iter().all(|change| imported_change(change, workers) || meta.provider == syntra_core::event::ProviderKind::Kimi && imported_turn(change, workers)) {
                    return Err(Error::InvalidPatch);
                }
                through = batch.through;
            }
            if through == 0 || meta.history.source.is_none() || meta.external_id.is_some() || meta.settings.permissions != syntra_core::command::PermissionMode::Ask {
                return Err(Error::InvalidPatch);
            }
            catalog::create(db, meta)?;
            blocks::apply(db, batches.iter())
        })
    }

    pub fn set_history(&self, meta: SessionMeta, expected: Option<NativeId>, boundary: Option<Batch>) -> Result<Ticket<()>> {
        self.transaction(true, move |db| {
            if let Some(batch) = &boundary {
                if batch.session != meta.id || meta.external_id.is_none() || meta.external_id == expected || meta.history.previous.last().map(|(key, _)| key) != expected.as_ref() {
                    return Err(Error::InvalidPatch);
                }
                validate(db, std::slice::from_ref(batch), &mut HashMap::new())?;
                blocks::apply(db, std::iter::once(batch))?;
            } else if meta.external_id != expected && !(expected.is_none() && catalog::adopts_import(&meta)) {
                return Err(Error::InvalidPatch);
            }
            catalog::history(db, meta, expected)
        })
    }
    pub fn settle_disconnected(&self, id: SessionId, now: i64) -> Result<Ticket<()>> {
        self.transaction(true, move |db| {
            revision(db, id)?;
            db.execute("UPDATE sessions SET turn_open=0 WHERE id=?", [id.0])?;
            db.execute("UPDATE blocks SET pending=2 WHERE session=? AND pending=1", [id.0])?;
            let data: Option<Vec<u8>> = db.query_row("SELECT data FROM workers WHERE session=? AND running=1", [id.0], |row| row.get(0)).optional()?;
            if let Some(data) = data {
                let mut workers: syntra_core::workers::Workers = decode(&data)?;
                workers.lose(now, |_| true);
                db.execute("UPDATE workers SET running=0,data=? WHERE session=?", (encode(&workers)?, id.0))?;
            }
            Ok(())
        })
    }

    pub fn bind_external(&self, s: SessionId, id: NativeId, facts: impl Into<Option<TargetFacts>>) -> Result<Ticket<()>> {
        let facts = facts.into();
        self.action(move |db| catalog::bind(db, s, id, facts))
    }
    pub fn contact(&self, target: Target, facts: TargetFacts) -> Result<Ticket<()>> {
        self.action(move |db| catalog::contact(db, &target, &facts))
    }
    pub fn edit_session(&self, s: SessionId, edit: SessionEdit) -> Result<Ticket<()>> {
        self.transaction(matches!(edit, SessionEdit::Queue(_)), move |db| catalog::edit(db, s, edit))
    }
    pub fn save_draft(&self, s: SessionId, d: Draft) -> Result<Ticket<()>> {
        self.transaction(true, move |db| catalog::draft(db, s, d, false))
    }
    pub fn save_view(&self, s: SessionId, at_revision: u64, v: ViewState) -> Result<Ticket<()>> {
        self.action(move |db| catalog::view(db, s, at_revision, v))
    }
    pub fn save_interrupted(&self, views: Vec<(SessionId, u64, ViewState)>, notes: Vec<Batch>) -> Result<Ticket<()>> {
        self.transaction(true, move |db| {
            validate(db, &notes, &mut HashMap::new())?;
            for (session, revision, view) in views {
                catalog::view(db, session, revision, view)?;
                db.execute("UPDATE sessions SET interrupted=1 WHERE id=? AND interrupted=2", [session.0])?;
            }
            blocks::apply(db, notes.iter())
        })
    }
    pub fn save_layout(&self, w: WindowId, l: Layout) -> Result<Ticket<()>> {
        self.action(move |db| catalog::layout(db, w, l))
    }
    pub fn save_settings(&self, v: Settings) -> Result<Ticket<()>> {
        self.action(move |db| {
            catalog::preserve_settings(db)?;
            db.execute("INSERT INTO settings VALUES(1,?) ON CONFLICT(id) DO UPDATE SET data=excluded.data", [to_record(&v)?])?;
            Ok(())
        })
    }
    pub fn save_quota(&self, v: QuotaCache) -> Result<Ticket<()>> {
        self.action(move |db| catalog::quota(db, v))
    }
    pub fn save_limits(&self, v: QuotaCache) -> Result<Ticket<()>> {
        self.transaction(true, move |db| catalog::quota(db, v))
    }
    pub fn clear_session(&self, s: SessionId, expected: u64) -> Result<Ticket<()>> {
        self.transaction(true, move |db| {
            if revision(db, s)? != expected || db.prepare_cached("SELECT 1 FROM message_queue WHERE session=?")?.exists([s.0])? {
                return Err(Error::InvalidPatch);
            }
            let mut meta = catalog::metadata(db, s)?;
            meta.clear_context();
            if db.execute("UPDATE sessions SET external_id=NULL,title=?,meta=?,revision=revision+1,interrupted=0 WHERE id=? AND turn_open=0", (&meta.title, to_record(&meta)?, s.0))? != 1 {
                return Err(Error::InvalidPatch);
            }
            catalog::title(db, &meta)?;
            trash::clear(db, s)?;
            for sql in [
                "DELETE FROM streams WHERE session=?",
                "DELETE FROM workers WHERE session=?",
                "DELETE FROM session_failures WHERE session=?",
                "DELETE FROM finished_turns WHERE session=?",
                "DELETE FROM statistics WHERE session=?",
                "DELETE FROM qwen_cursors WHERE session=?",
            ] {
                db.execute(sql, [s.0])?;
            }
            catalog::view(db, s, expected + 1, ViewState::default())
        })
    }

    pub fn delete_session(&self, s: SessionId, now_ms: i64) -> Result<Ticket<()>> {
        self.transaction(true, move |db| {
            revision(db, s)?;
            db.execute("DELETE FROM message_queue WHERE session=?", [s.0])?;
            db.execute("UPDATE sessions SET deleted_ms=? WHERE id=?", (now_ms, s.0))?;
            Ok(())
        })
    }
}

fn imported_change(change: &syntra_core::session::Change, workers: Option<&syntra_core::workers::Workers>) -> bool {
    use syntra_core::{
        session::Change,
        transcript::{Body, Delivery, Patch},
    };
    match change {
        Change::Workers(registry) => {
            workers.is_some()
                && registry.all().len() <= 500
                && registry.all().iter().all(|w| w.kind == syntra_core::event::WorkerKind::Agent && w.status != syntra_core::event::WorkerStatus::Running && !w.can_stop && !w.can_message && w.output_path.is_none() && w.id.as_str().starts_with("archive/agent/"))
        }
        Change::Block { stream: Scope::Worker(id), .. } if workers.and_then(|w| w.get(id)).is_none() => false,
        Change::Block { patch: Patch::Put { block, .. }, .. } => {
            matches!(
                &block.body,
                Body::User { delivery: Delivery::Accepted, steering: false, .. } | Body::Assistant { complete: true, .. } | Body::Work(_) | Body::Image { image: syntra_core::event::ImageSource::Encoded { .. }, .. } | Body::Notice { .. } | Body::Cybersecurity { .. }
            )
        }
        Change::Block { patch: Patch::Output { .. }, .. } => true,
        _ => false,
    }
}

fn imported_turn(change: &syntra_core::session::Change, workers: Option<&syntra_core::workers::Workers>) -> bool {
    use syntra_core::{
        event::ApprovalSubject,
        session::Change,
        transcript::{Body, Patch},
    };
    match change {
        Change::Turn(turn) => statistics::imported(turn) && turn.source.is_none() && turn.first < turn.end && turn.git.is_none(),
        Change::Block { stream: Scope::Worker(id), .. } if workers.and_then(|w| w.get(id)).is_none() => false,
        Change::Block { patch: Patch::FinishReply { .. }, .. } => true,
        Change::Block { patch: Patch::Put { block, .. }, .. } => match &block.body {
            Body::Plan { .. } | Body::Boundary { .. } => true,
            Body::Approval { request, worker: None, resolution: Some(_), .. } => request.id.connection.0 == 0 && matches!(request.subject, ApprovalSubject::Questions(_)),
            _ => false,
        },
        _ => false,
    }
}

fn validate(db: &Connection, batches: &[Batch], accepted: &mut HashMap<SessionId, u64>) -> Result<()> {
    let mut through = HashMap::new();
    for b in batches {
        let expected = match through.get(&b.session).or_else(|| accepted.get(&b.session)) {
            Some(&r) => r,
            None => revision(db, b.session)?,
        };
        if b.from != expected || b.through <= b.from {
            return Err(Error::Revision { session: b.session, expected, from: b.from });
        }
        through.insert(b.session, b.through);
    }
    accepted.extend(through);
    Ok(())
}
fn persist(db: &mut Connection, writes: &mut [Write]) -> Result<()> {
    let durable = writes.iter().any(|w| w.draft.is_some());
    db.pragma_update(None, "synchronous", if durable { "FULL" } else { "NORMAL" })?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut accepted = HashMap::new();
    for w in writes.iter_mut() {
        let submission = w.draft.and_then(|_| w.batches.first()).and_then(|b| blocks::queued(b).map(|key| (b.session.0, key)));
        if let Some(params) = submission {
            if tx.prepare_cached("SELECT 1 FROM submissions WHERE session=? AND message=?")?.exists(params)? {
                w.rejected = Some(Error::DuplicateMessage);
                continue;
            }
        }
        match validate(&tx, &w.batches, &mut accepted) {
            Ok(()) => {
                if let Some(params) = submission {
                    tx.execute("INSERT INTO submissions VALUES(?,?)", params)?;
                }
            }
            Err(e @ (Error::Missing | Error::Trashed | Error::Revision { .. })) => w.rejected = Some(e),
            Err(e) => return Err(e),
        }
    }
    let valid = writes.iter().filter(|w| w.rejected.is_none());
    blocks::apply(&tx, valid.clone().flat_map(|w| &w.batches))?;
    for w in valid {
        if let (Some(revision), Some(batch)) = (w.draft, w.batches.first()) {
            if !queue::consume(&tx, batch)? {
                catalog::draft(&tx, batch.session, Draft { revision, ..Default::default() }, true)?;
            }
        }
    }
    tx.commit()?;
    TRANSACTIONS.fetch_add(1, Ordering::Relaxed);
    Ok(())
}
fn wait_or_erase(db: &mut Connection, input: &Receiver<Command>, trash: &mut Option<trash::Trash>, indexing: &mut bool) -> Option<Command> {
    while let Some(old) = trash.as_mut() {
        match input.recv_deadline(old.deadline) {
            Ok(command) => return Some(command),
            Err(RecvTimeoutError::Disconnected) => return None,
            Err(RecvTimeoutError::Timeout) => match old.erase_some(db) {
                Ok(true) => continue,
                Ok(false) => *trash = None,
                Err(error) => {
                    eprintln!("Syntra: history cleanup interrupted: {error}");
                    *trash = None;
                }
            },
        }
    }
    while *indexing {
        match input.recv_timeout(Duration::from_millis(32)) {
            Ok(command) => return Some(command),
            Err(RecvTimeoutError::Disconnected) => return None,
            Err(RecvTimeoutError::Timeout) => match statistics::backfill(db) {
                Ok(more) => *indexing = more,
                Err(e) => {
                    eprintln!("Syntra: statistics indexing interrupted: {e}");
                    *indexing = false;
                }
            },
        }
    }
    input.recv().ok()
}
fn write_loop(db: &mut Connection, input: Receiver<Command>, pending: Arc<AtomicUsize>, mut trash: Option<trash::Trash>) {
    let mut next = None;
    let mut failure = None;
    let mut indexing = true;
    while let Some(command) = next.take().or_else(|| wait_or_erase(db, &input, &mut trash, &mut indexing)) {
        match command {
            Command::Write(first) => {
                let deadline = Instant::now() + WINDOW;
                let mut writes = vec![first];
                let mut bytes = 0;
                let mut count = 0;
                while let Some(w) = writes.last() {
                    bytes += w.bytes;
                    count += w.batches.iter().map(|b| b.changes.len().max(1)).sum::<usize>().max(1);
                    if w.buffered || bytes >= PAGE_LIMIT || count >= CAPACITY || Instant::now() >= deadline {
                        break;
                    }
                    match input.recv_deadline(deadline) {
                        Ok(Command::Write(w)) => writes.push(w),
                        other => {
                            next = other.ok();
                            break;
                        }
                    }
                }
                let result = persist(db, &mut writes);
                pending.fetch_sub(bytes, Ordering::AcqRel);
                for mut w in writes {
                    let result = w.rejected.map_or_else(|| result.clone(), Err);
                    if let Err(e) = &result {
                        failure = Some(e.clone())
                    }
                    if result.is_ok() {
                        for b in w.batches {
                            (w.ack)(b.session, b.through)
                        }
                    }
                    let _ = w.done.send(result);
                }
            }
            Command::Action(action, done, durable) => {
                let result = (|| {
                    db.pragma_update(None, "synchronous", if durable { "FULL" } else { "NORMAL" })?;
                    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
                    action(&tx)?;
                    tx.commit()?;
                    TRANSACTIONS.fetch_add(1, Ordering::Relaxed);
                    Ok(())
                })();
                let _ = done.send(result);
            }
            Command::Flush(done) => {
                let _ = done.send(failure.take().map_or(Ok(()), Err));
            }
        }
    }
}

#[derive(Clone, Copy, Hash, Eq, PartialEq)]
enum Kind {
    Index,
    Blocks,
    Leaf,
    Find,
    Search,
    Export,
    Other,
}
type Requests = HashMap<(u64, Kind), Weak<AtomicBool>>;
type ReadAction = dyn Fn(&Connection, &Receiver<Job>) -> bool + Send;
struct Job(Box<ReadAction>);

#[derive(Clone)]
pub struct Reads {
    stats_path: Arc<PathBuf>,
    actions: Weak<Sender<Command>>,
    screen: Sender<Job>,
    background: Sender<Job>,
    view: Option<u64>,
    active: Arc<Mutex<Requests>>,
}
impl Reads {
    pub fn statistics(&self, query: &syntra_core::statistics::Query, task: &syntra_core::statistics::Task, cancelled: impl Fn() -> bool) -> Result<syntra_core::statistics::Report> {
        let writer = self.actions.upgrade().ok_or(Error::Closed)?;
        if matches!(task, syntra_core::statistics::Task::Clear) {
            statistics::validate_range(query)?;
            let (done, ticket) = reply();
            enqueue(writer.as_ref(), Command::Action(Box::new(statistics::clear), done, true))?;
            ticket.wait()?;
        }
        let db = schema::reader(&self.stats_path)?;
        let tx = db.unchecked_transaction()?;
        statistics::query(&tx, query, task, cancelled)
    }

    pub fn view(&self, id: u64) -> Self {
        Self { view: Some(id), ..self.clone() }
    }
    fn request<T: Send + 'static>(&self, kind: Kind, read: impl Fn(&Connection) -> Result<T> + Send + 'static) -> Result<Ticket<T>> {
        let background = matches!(kind, Kind::Search | Kind::Find | Kind::Export);
        let (sender, mut t) = reply();
        let token = Arc::<AtomicBool>::default();
        t.cancelled = Arc::downgrade(&token);
        let cancel = token.clone();
        let job = Job(Box::new(move |db, front| {
            let cancelled = cancel.clone();
            let screen = front.clone();
            let preempt = Arc::<AtomicBool>::default();
            let interrupted = preempt.clone();
            db.progress_handler(
                1000,
                Some(move || {
                    if background && !screen.is_empty() {
                        interrupted.store(true, Ordering::Release);
                        return true;
                    }
                    cancelled.load(Ordering::Acquire)
                }),
            );
            let result = (|| {
                if cancel.load(Ordering::Acquire) {
                    return Err(Error::Cancelled);
                }
                let tx = db.unchecked_transaction()?;
                let result = read(&tx)?;
                tx.commit()?;
                Ok(result)
            })();
            db.progress_handler(0, None::<fn() -> bool>);
            let result = if cancel.load(Ordering::Acquire) {
                Err(Error::Cancelled)
            } else if preempt.load(Ordering::Acquire) {
                return false;
            } else {
                result
            };
            let _ = sender.send(result);
            true
        }));
        let queue = if background { &self.background } else { &self.screen };
        if let Some(view) = self.view.filter(|_| kind != Kind::Other) {
            let mut active = self.active.lock().map_err(|_| Error::Closed)?;
            active.retain(|_, flag| flag.strong_count() > 0);
            enqueue(queue, job)?;
            if let Some(old) = active.insert((view, kind), Arc::downgrade(&token)).and_then(|w| w.upgrade()) {
                old.store(true, Ordering::Release);
            }
        } else {
            enqueue(queue, job)?
        }
        Ok(t)
    }
    pub fn snapshot(&self) -> Result<Ticket<Snapshot>> {
        self.request(Kind::Other, catalog::snapshot)
    }
    pub fn load(&self, s: SessionId) -> Result<Ticket<StoredSession>> {
        self.request(Kind::Other, move |db| catalog::load(db, s))
    }
    pub fn icon(&self, p: ProjectId) -> Result<Ticket<Option<Icon>>> {
        self.request(Kind::Other, move |db| Ok(db.query_row("SELECT revision,original FROM icons WHERE project=?", [p.0], |r| Ok(Icon { revision: r.get(0)?, original: r.get(1)? })).optional()?))
    }
    pub fn icon_source(&self, p: ProjectId) -> Result<Ticket<Option<Vec<u8>>>> {
        self.request(Kind::Other, move |db| Ok(db.query_row("SELECT source FROM icon_sources WHERE project=?", [p.0], |r| r.get(0)).optional()?))
    }
    pub fn image(&self, session: SessionId, key: NativeId, preview: bool) -> Result<Ticket<StoredImage>> {
        self.request(Kind::Other, move |db| images::read(db, session, &key, preview))
    }
    pub fn missing_image(&self, session: SessionId, key: NativeId) -> Result<Ticket<ImageOrigin>> {
        self.request(Kind::Other, move |db| images::missing(db, session, &key))
    }
    pub fn turn_git(&self, s: SessionId, block: BlockId) -> Result<Ticket<Option<syntra_core::git::TurnGit>>> {
        self.request(Kind::Other, move |db| {
            revision(db, s)?;
            Ok(blocks::turns::at(db, s, block)?.and_then(|record| record.git))
        })
    }
    pub fn usage(&self, s: SessionId, block: BlockId) -> Result<Ticket<Option<syntra_core::event::TurnUsage>>> {
        self.request(Kind::Other, move |db| {
            revision(db, s)?;
            Ok(blocks::turns::at(db, s, block)?.and_then(|record| record.usage))
        })
    }
    pub fn turn(&self, s: SessionId, block: BlockId, native: bool, russian: bool) -> Result<Ticket<Option<TurnPreview>>> {
        self.request(Kind::Export, move |db| blocks::turns::preview(db, s, block, native, russian))
    }
    pub fn latest_turn(&self, session: SessionId) -> Result<Ticket<Option<BlockId>>> {
        self.request(Kind::Export, move |db| blocks::turns::latest(db, session))
    }
    pub fn rewind_preview(&self, session: SessionId, block: BlockId) -> Result<Ticket<Option<TurnPreview>>> {
        self.request(Kind::Export, move |db| blocks::turns::rewind(db, session, block))
    }
    pub fn index(&self, s: SessionId, scope: Scope) -> Result<Ticket<Index>> {
        self.request(Kind::Index, move |db| blocks::index(db, s, &scope))
    }
    pub fn blocks(&self, s: SessionId, scope: Scope, range: Range<u32>) -> Result<Ticket<Blocks>> {
        self.request(Kind::Blocks, move |db| blocks::read(db, s, &scope, range.clone()))
    }
    pub fn export(&self, s: SessionId, scope: Scope, range: Range<u32>) -> Result<Ticket<Blocks>> {
        self.request(Kind::Export, move |db| blocks::read(db, s, &scope, range.clone()))
    }
    pub fn read_leaf(&self, s: SessionId, scope: Scope, block: BlockId, leaf: Leaf, from: u64, limit: u32) -> Result<Ticket<LeafPage>> {
        self.request(Kind::Leaf, move |db| blocks::leaf(db, s, &scope, block, leaf, from, limit))
    }
    pub fn search(&self, query: impl Into<String>, limit: u32) -> Result<Ticket<Vec<HistoryHit>>> {
        let query = query.into();
        self.request(Kind::Search, move |db| search::history(db, &query, limit))
    }
    pub fn find(&self, s: SessionId, scope: Scope, query: impl Into<String>) -> Result<Ticket<Vec<BlockId>>> {
        let query = query.into();
        self.request(Kind::Find, move |db| search::find(db, s, &scope, &query))
    }
}

fn read_loop(db: Connection, front: Receiver<Job>, back: Receiver<Job>, stop: Receiver<()>) {
    let mut paused = None;
    loop {
        let job = if paused.is_some() {
            if stop.try_recv().is_ok() {
                return;
            }
            front.try_recv().ok().or_else(|| paused.take())
        } else {
            select_biased! {
                recv(stop)->_=>return,
                recv(front)->value=>value.ok(),
                recv(back)->value=>value.ok(),
            }
        };
        let Some(job) = job else { return };
        if !(job.0)(&db, &front) {
            paused = Some(job)
        }
    }
}

#[cfg(test)]
mod tests;
