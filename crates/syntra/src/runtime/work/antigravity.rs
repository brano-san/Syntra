use super::*;
use syntra_host::proto::{Launch, Program};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::runtime) enum Oversized {
    Reject,
    Link,
}

impl Pool {
    pub(in crate::runtime) fn prepare_media(&mut self, id: SessionId, conn: ConnectionId, target: &Target, attachments: &[Attachment], oversized: Oversized) -> Result<u64> {
        let effect = Effect::CheckAttachments { request: 0, target: target.clone(), files: Vec::new() };
        self.queue_with_check(effect, None, &[], Some(Check::Media(id, conn, attachments.to_vec(), oversized)))?;
        Ok(self.next)
    }

    pub(in crate::runtime) fn cancel_agy_probe(&self, conn: ConnectionId) {
        self.cancel(Key::Antigravity(conn));
    }

    pub(in crate::runtime) fn cancel_antigravity(&self, conn: ConnectionId) {
        for (key, c, _) in self.pending.values() {
            if matches!(key, Key::Antigravity(connection) | Key::AntigravityIdentity(connection) | Key::Media(_, connection) if *connection == conn) {
                c.cancel();
            }
        }
    }
}

impl Engine {
    pub(in crate::runtime) fn check_antigravity(&mut self, conn: ConnectionId, scope: &QuotaScope, identity: bool) -> Result<()> {
        let p = self.processes.get(&conn).ok_or(Error::Closed)?;
        if p.agy_override.as_deref() != self.settings.provider_path(scope.provider, &scope.target) {
            return Err(Error::TargetMismatch);
        }
        let plan = self.profile_launch(p).ok_or(Error::TargetMismatch)?;
        let launch = Launch { program: Program::Named(plan.program), args: vec![], env: plan.env, cwd: self.facts.get(&scope.target).ok_or(Error::Closed)?.home.clone() };
        let effect = Effect::RefreshQuota { login: scope.login, provider: scope.provider, target: scope.target.clone(), profile: self.quota.profile(scope), request: 0 };
        let request = if identity { Request::AntigravityIdentity { launch, executable: p.executable.clone().ok_or(Error::Closed)? } } else { Request::AntigravityProbe { launch, executable: p.executable.clone().ok_or(Error::Closed)?, asked_ms: self.ms } };
        self.pool.queue_with_check(effect, None, &[], Some(Check::Antigravity(conn, Box::new(request))))?;
        if !identity {
            self.processes.get_mut(&conn).ok_or(Error::Closed)?.agy_job = Some(self.pool.next);
        }
        Ok(())
    }

    pub(in crate::runtime) fn agy_identity(&mut self, conn: ConnectionId, identity: Result<Option<u64>>) {
        let Some(p) = self.processes.get_mut(&conn).filter(|p| p.scope.provider == ProviderKind::Antigravity) else { return };
        if p.account_until.take().is_none() {
            return;
        }
        let reason = if self.closing.is_some() || !self.settings.enabled(p.scope.provider) {
            Some(DisconnectReason::Requested)
        } else if identity.is_err() || p.agy_override.as_deref() != self.settings.provider_path(p.scope.provider, &p.scope.target) || self.auth.values().any(|a| a.scope == p.scope) {
            Some(DisconnectReason::HistoryUnverified)
        } else {
            p.agy_account = identity.ok().flatten();
            p.members.iter().filter_map(|id| self.sessions.get(id)).find_map(|s| p.account_error(s.meta.history.account))
        };
        if let Some(reason) = reason {
            self.stop(conn, reason, phrase!("Cannot verify the original Antigravity account. Check the CLI and sign-in.", "Не удалось подтвердить исходный аккаунт Antigravity. Проверьте CLI и вход.").into());
        } else {
            self.begin_protocol(conn);
        }
    }
}

fn matches_media(kind: &str, data: &[u8]) -> bool {
    let riff = |tag: &[u8]| data.starts_with(b"RIFF") && data.get(8..12) == Some(tag);
    match kind {
        "image/png" => data.starts_with(b"\x89PNG\r\n\x1a\n"),
        "image/jpeg" => data.starts_with(&[255, 216, 255]),
        "image/gif" => data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a"),
        "image/webp" => riff(b"WEBP"),
        "application/pdf" => data.starts_with(b"%PDF-"),
        "audio/mpeg" | "audio/mp3" => data.starts_with(b"ID3") || matches!(data, [255, b, ..] if b & 0xe0 == 0xe0),
        "audio/aac" => matches!(data, [255, b, ..] if b & 0xf6 == 0xf0),
        "audio/wav" => riff(b"WAVE"),
        "audio/ogg" => data.starts_with(b"OggS"),
        "audio/flac" => data.starts_with(b"fLaC"),
        "audio/mp4" | "video/mp4" | "video/quicktime" => data.get(4..8) == Some(b"ftyp"),
        "audio/webm" | "video/webm" => data.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]),
        "video/mpeg" => matches!(data, [0, 0, 1, 0xba | 0xb3, ..]),
        _ => false,
    }
}

pub(super) fn read_media(port: &dyn WorkPort, cancel: &Cancellation, target: &Target, files: Vec<Attachment>, oversized: Oversized) -> Result<Vec<(TargetPath, Vec<u8>)>> {
    if files.len() > 64 {
        return Err(Error::TooLarge);
    }
    let mut budget = if oversized == Oversized::Link { 6 << 20 } else { 30 << 20 };
    let mut media = Vec::new();
    for file in files {
        cancel.check()?;
        let source = file.source;
        let absolute = if cfg!(windows) && target.is_local() { Path::new(source.path.as_ref()).is_absolute() } else { source.path.starts_with('/') };
        if source.target != *target || !absolute || !valid_path(target, &source.path) || source.path.split(['/', '\\']).any(|s| matches!(s, "." | "..")) {
            return Err(Error::TargetMismatch);
        }
        let info = stat(port, target, source.path.to_string(), None, cancel)?;
        if info.directory {
            return Err(Error::InvalidData);
        }
        let kind = file.media_type.as_str();
        if !file.image && !kind.starts_with("image/") && !kind.starts_with("video/") && !kind.starts_with("audio/") && kind != "application/pdf" {
            continue;
        }
        let limit = budget.min(20 << 20);
        let link = oversized == Oversized::Link && !file.image;
        if info.size > limit as u64 {
            if link {
                continue;
            }
            return Err(Error::TooLarge);
        }
        let data = read(port, &source, limit, cancel)?;
        if data.len() as u64 != info.size || !matches_media(kind, &data) {
            if link {
                continue;
            }
            return Err(Error::InvalidData);
        }
        budget -= data.len();
        media.push((source, data));
    }
    Ok(media)
}
