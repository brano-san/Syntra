pub(super) mod files;

use files::{digest, exists, identity, lock_file, matches_file, record, regular, sync_dir, Identity};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use syntra_core::update::{Failure, Obstacle};

#[cfg(test)]
mod tests;

const GATE: &str = ".syntra-update.lock";
const USERS: &str = ".syntra-running.lock";
const PENDING: &str = ".syntra-update.pending";
const CONFIRMED: &str = ".syntra-update.confirmed";
const TOKEN: &str = "SYNTRA_UPDATE_TOKEN";
const FAILED: &str = "SYNTRA_UPDATE_FAILED";
const CANDIDATE: &str = if cfg!(windows) { ".exe" } else { ".new" };
const REASONS: [(&str, Failure); 7] = [("restart", Failure::Restart), ("save", Failure::Save), ("processes", Failure::Processes), ("output", Failure::Output), ("invalid", Failure::Invalid), ("io", Failure::Io), ("busy", Failure::Busy)];
const ACK_LIMIT: Duration = Duration::from_secs(60);

type Hash = [u8; 32];
type Start = fn(&Path, Result<u128, Failure>) -> Result<Child, Failure>;

pub(super) fn io(error: std::io::Error) -> Failure {
    match error.kind() {
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::ResourceBusy | std::io::ErrorKind::ExecutableFileBusy => Failure::Busy,
        #[cfg(windows)]
        _ if matches!(error.raw_os_error(), Some(32 | 33)) => Failure::Busy,
        _ => Failure::Io,
    }
}

pub(super) fn lock_error(error: TryLockError) -> Failure {
    match error {
        TryLockError::WouldBlock => Failure::Busy,
        TryLockError::Error(e) => io(e),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    schema: u8,
    id: u128,
    from: Hash,
    to: Hash,
}

impl Record {
    fn backup(&self, root: &Path) -> PathBuf {
        root.join(format!(".syntra-{:032x}.previous", self.id))
    }
}

struct Pending {
    id: u128,
    file: Option<(Identity, Hash)>,
}

struct Local {
    exe: PathBuf,
    root: PathBuf,
    original: Identity,
    users: File,
    handover: Option<Record>,
    replaced: bool,
    start: Start,
    stage: Mutex<Option<Pending>>,
}

pub(crate) struct Installation(Result<Local, Option<Obstacle>>);

impl Installation {
    pub(crate) fn open(before_relaunch: impl FnOnce()) -> Result<Self, Failure> {
        let exe = std::env::current_exe().and_then(fs::canonicalize).map_err(io)?;
        let token = std::env::var(TOKEN).ok().and_then(|t| u128::from_str_radix(&t, 16).ok());
        Self::at(exe, token, launch, before_relaunch)
    }

    fn at(exe: PathBuf, token: Option<u128>, start: Start, before_relaunch: impl FnOnce()) -> Result<Self, Failure> {
        let root = exe.parent().ok_or(Failure::Invalid)?.to_owned();
        let packaged = exists(&root.join(".syntra-managed"));
        if let Err(obstacle) = files::updatable(&exe, std::env::var_os("HOME").map(PathBuf::from)) {
            return Ok(Self(Err(obstacle.filter(|_| packaged == Ok(false)))));
        }
        if packaged? {
            return Ok(Self(Err(None)));
        }
        let locks = lock_file(&root.join(GATE)).and_then(|gate| lock_file(&root.join(USERS)).map(|users| (gate, users)));
        let (gate, users) = match locks {
            Ok(files) => files,
            Err(Failure::Io) if !exists(&root.join(PENDING))? => return Ok(Self(Err(None))),
            Err(error) => return Err(error),
        };
        let acquired = gate.try_lock().map_err(lock_error);
        if acquired.is_err() && token.is_none() {
            acquired?;
        }
        let pending = record(&root.join(PENDING))?;
        let handover = pending.filter(|r| Some(r.id) == token);
        if handover.is_none() {
            acquired?;
        }
        let current = regular(&exe)?;
        let original = identity(&current)?;
        let mut local = Local { exe, root, original, users, handover, replaced: false, start, stage: Mutex::new(None) };
        if let Some(ticket) = handover {
            if digest(&current)? != ticket.to {
                return Err(Failure::Invalid);
            }
        } else if local.foreign(&current)?.is_some() {
            local.replaced = true;
        } else if let Some(ticket) = pending {
            local.users.try_lock().map_err(lock_error)?;
            let changed = local.restore(ticket)?;
            local.users.unlock().map_err(io)?;
            if changed {
                drop(gate);
                before_relaunch();
                start(&local.exe, Err(Failure::Restart))?;
                return Err(Failure::Restart);
            }
        } else {
            local.clean_confirmed()?;
        }
        local.users.try_lock_shared().map_err(lock_error)?;
        Ok(Self(Ok(local)))
    }

    pub(crate) fn managed(&self) -> bool {
        self.0.is_err()
    }

    pub(crate) fn obstacle(&self) -> Option<Obstacle> {
        match &self.0 {
            Ok(local) => local.replaced.then(|| Obstacle::Replaced(local.exe.to_string_lossy().into_owned())),
            Err(obstacle) => obstacle.clone(),
        }
    }

    pub(crate) fn settle(&mut self) -> Result<(), Failure> {
        let local = self.0.as_mut().map_err(|_| Failure::Unsupported)?;
        local.settle()?;
        local.replaced = false;
        Ok(())
    }

    pub(crate) fn sweep(&self) {
        let Ok(local) = &self.0 else { return };
        let abandoned = files::candidates(&local.root);
        if abandoned.is_empty() {
            return;
        }
        let Ok(_gate) = local.exclusive() else { return };
        for path in abandoned {
            let _ = fs::remove_file(path);
        }
        let _ = local.users.unlock();
        let _ = local.users.try_lock_shared();
    }

    pub(crate) fn candidate(&self) -> Result<PathBuf, Failure> {
        let local = self.0.as_ref().map_err(|_| Failure::Unsupported)?;
        if local.replaced || identity(&regular(&local.exe)?)? != local.original {
            return Err(Failure::Invalid);
        }
        let id = files::nonce()?;
        let path = local.staged(id);
        if exists(&path)? {
            return Err(Failure::Busy);
        }
        *local.stage.lock().map_err(|_| Failure::Busy)? = Some(Pending { id, file: None });
        Ok(path)
    }

    pub(crate) fn seal(&self, path: &Path, expected: Hash) -> Result<(), Failure> {
        let local = self.0.as_ref().map_err(|_| Failure::Unsupported)?;
        let mut stage = local.stage.lock().map_err(|_| Failure::Busy)?;
        let pending = stage.as_mut().filter(|s| local.staged(s.id) == path && s.file.is_none()).ok_or(Failure::Invalid)?;
        pending.file = Some((files::stage(path, expected)?, expected));
        Ok(())
    }

    pub(crate) fn confirm(&self) {
        let Ok(local) = &self.0 else { return };
        let Some(ticket) = local.handover else { return };
        let pending = local.root.join(PENDING);
        let done = local.root.join(CONFIRMED);
        if record(&pending) == Ok(Some(ticket)) && exists(&done) == Ok(false) && fs::rename(pending, done).is_ok() {
            let _ = sync_dir(&local.root);
            syntra_gfx::diagnostics::event("update.confirmed", 0);
            let _ = local.finish_handover(ticket);
        }
    }

    pub(crate) fn restart(&self, candidate: &Path) -> Result<(), Failure> {
        let local = self.0.as_ref().map_err(|_| Failure::Unsupported)?;
        local.restart(candidate, local.start)
    }

    pub(crate) fn reopen(&self, reason: Failure) -> Result<(), Failure> {
        let local = self.0.as_ref().map_err(|_| Failure::Unsupported)?;
        local.relaunch(reason, local.start)
    }
}

impl Local {
    fn staged(&self, id: u128) -> PathBuf {
        self.root.join(format!(".syntra-{id:032x}{CANDIDATE}"))
    }

    fn foreign(&self, current: &File) -> Result<Option<(Record, PathBuf)>, Failure> {
        for (name, unconfirmed) in [(PENDING, true), (CONFIRMED, false)] {
            let marker = self.root.join(name);
            if let Some(ticket) = record(&marker)? {
                let live = digest(current)?;
                if live != ticket.to && !(unconfirmed && live == ticket.from) {
                    return Ok(Some((ticket, marker)));
                }
            }
        }
        Ok(None)
    }

    fn settle(&self) -> Result<(), Failure> {
        let gate = lock_file(&self.root.join(GATE))?;
        gate.try_lock().map_err(lock_error)?;
        let current = regular(&self.exe)?;
        if identity(&current)? != self.original {
            return Err(Failure::Restart);
        }
        let Some((ticket, marker)) = self.foreign(&current)? else { return Ok(()) };
        self.discard(ticket);
        match matches_file(&ticket.backup(&self.root), ticket.from) {
            Err(Failure::Invalid) => {
                fs::remove_file(marker).map_err(io)?;
                sync_dir(&self.root)
            }
            _ => self.cleanup(ticket, &marker),
        }
    }

    fn discard(&self, ticket: Record) {
        let path = self.staged(ticket.id);
        if matches_file(&path, ticket.to).is_ok() {
            let _ = fs::remove_file(path);
        }
    }

    fn exclusive(&self) -> Result<File, Failure> {
        let gate = lock_file(&self.root.join(GATE))?;
        gate.try_lock().map_err(lock_error)?;
        if exists(&self.root.join(PENDING))? {
            return Err(Failure::Busy);
        }
        self.clean_confirmed()?;
        if identity(&regular(&self.exe)?)? != self.original {
            return Err(Failure::Invalid);
        }
        self.users.unlock().map_err(io)?;
        if let Err(e) = self.users.try_lock() {
            self.users.try_lock_shared().map_err(lock_error)?;
            return Err(lock_error(e));
        }
        Ok(gate)
    }

    fn finish_handover(&self, ticket: Record) -> Result<(), Failure> {
        let gate = lock_file(&self.root.join(GATE))?;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match gate.try_lock().map_err(lock_error) {
                Ok(()) => break,
                Err(Failure::Busy) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(40)),
                Err(error) => return Err(error),
            }
        }
        let receipt = self.root.join(CONFIRMED);
        if record(&receipt)? == Some(ticket) && identity(&regular(&self.exe)?)? == self.original {
            self.cleanup(ticket, &receipt)?;
        }
        Ok(())
    }

    fn clean_confirmed(&self) -> Result<(), Failure> {
        let receipt = self.root.join(CONFIRMED);
        if let Some(done) = record(&receipt)? {
            matches_file(&self.exe, done.to)?;
            self.cleanup(done, &receipt)?;
        }
        Ok(())
    }

    fn cleanup(&self, ticket: Record, marker: &Path) -> Result<(), Failure> {
        let backup = ticket.backup(&self.root);
        if exists(&backup)? {
            let verified = identity(&matches_file(&backup, ticket.from)?)?;
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                if identity(&regular(&backup)?)? != verified {
                    return Err(Failure::Invalid);
                }
                match fs::remove_file(&backup) {
                    Ok(()) => break,
                    Err(e) if cfg!(windows) && (e.kind() == std::io::ErrorKind::PermissionDenied || e.raw_os_error() == Some(32)) && Instant::now() < deadline => std::thread::sleep(Duration::from_millis(40)),
                    Err(e) => return Err(io(e)),
                }
            }
        }
        fs::remove_file(marker).map_err(io)?;
        sync_dir(&self.root)
    }

    fn restore(&self, ticket: Record) -> Result<bool, Failure> {
        syntra_gfx::diagnostics::event("update.rollback", 0);
        let marker = self.root.join(PENDING);
        if record(&marker)? != Some(ticket) {
            return Err(Failure::Invalid);
        }
        let live = digest(&regular(&self.exe)?)?;
        if live == ticket.to {
            self.restore_backup(ticket)?;
        } else if live != ticket.from {
            return Err(Failure::Invalid);
        }
        self.discard(ticket);
        self.cleanup(ticket, &marker)?;
        Ok(live == ticket.to)
    }

    fn restore_backup(&self, ticket: Record) -> Result<(), Failure> {
        let backup = ticket.backup(&self.root);
        let held = matches_file(&backup, ticket.from)?;
        fs::rename(backup, &self.exe).map_err(io)?;
        if identity(&held)? != identity(&matches_file(&self.exe, ticket.from)?)? {
            return Err(Failure::Invalid);
        }
        sync_dir(&self.root)
    }

    fn restart(&self, candidate: &Path, start: Start) -> Result<(), Failure> {
        let result = self.install(candidate, start);
        if let Err(reason) = result {
            self.relaunch(reason, start)?;
        }
        result
    }

    fn relaunch(&self, reason: Failure, start: Start) -> Result<(), Failure> {
        if regular(&self.exe).and_then(|file| identity(&file)) == Ok(self.original) {
            let _ = self.users.unlock();
            start(&self.exe, Err(reason))?;
        }
        Ok(())
    }

    fn install(&self, candidate: &Path, start: Start) -> Result<(), Failure> {
        let pending = self.stage.lock().map_err(|_| Failure::Busy)?.take().filter(|s| self.staged(s.id) == candidate).ok_or(Failure::Invalid)?;
        let (id, expected) = pending.file.ok_or(Failure::Invalid)?;
        let _gate = self.exclusive()?;
        let current = regular(&self.exe)?;
        let updated = matches_file(candidate, expected)?;
        let ticket = Record { schema: 1, id: pending.id, from: digest(&current)?, to: expected };
        if identity(&current)? != self.original || identity(&updated)? != id || ticket.from == expected || exists(&ticket.backup(&self.root))? {
            return Err(Failure::Invalid);
        }
        files::publish(&self.root, &ticket)?;
        let switched = self.replace(candidate, id, ticket);
        let released = self.users.unlock().map_err(io);
        let mut child = match switched.and(released).and_then(|()| start(&self.exe, Ok(ticket.id))) {
            Ok(child) => child,
            Err(e) => {
                self.restore(ticket)?;
                return Err(e);
            }
        };
        let receipt = self.root.join(CONFIRMED);
        let deadline = Instant::now() + ACK_LIMIT;
        loop {
            let exited = child.try_wait().map_err(io)?.is_some();
            if record(&receipt)? == Some(ticket) {
                return Ok(());
            }
            if exited {
                self.restore(ticket)?;
                return Err(Failure::Restart);
            }
            if Instant::now() >= deadline {
                return Err(Failure::Busy);
            }
            std::thread::sleep(Duration::from_millis(40));
        }
    }

    fn replace(&self, candidate: &Path, id: Identity, ticket: Record) -> Result<(), Failure> {
        let backup = ticket.backup(&self.root);
        fs::hard_link(&self.exe, &backup).map_err(io)?;
        if identity(&regular(&backup)?)? != self.original {
            return Err(Failure::Invalid);
        }
        sync_dir(&self.root)?;
        fs::rename(candidate, &self.exe).map_err(io)?;
        let published = sync_dir(&self.root).and_then(|_| matches_file(&self.exe, ticket.to)).and_then(|file| identity(&file));
        if published != Ok(id) {
            self.restore_backup(ticket)?;
            return Err(published.err().unwrap_or(Failure::Invalid));
        }
        Ok(())
    }
}

pub(super) fn failed() -> Option<Failure> {
    let value = std::env::var_os(FAILED)?;
    Some(REASONS.iter().find(|(name, _)| value == *name).map_or(Failure::Restart, |(_, reason)| *reason))
}

fn launch(path: &Path, id: Result<u128, Failure>) -> Result<Child, Failure> {
    let mut command = Command::new(path);
    command.env("SYNTRA_RESTARTED_FROM", env!("CARGO_PKG_VERSION"));
    match id {
        Ok(id) => command.env(TOKEN, format!("{id:032x}")).env_remove(FAILED),
        Err(reason) => command.env_remove(TOKEN).env(FAILED, REASONS.iter().find(|(_, failure)| *failure == reason).map_or("restart", |(name, _)| name)),
    };
    command.spawn().map_err(|_| Failure::Restart)
}
