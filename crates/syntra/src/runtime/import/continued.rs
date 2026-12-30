use super::*;
use syntra_core::quota::{Interruption, SessionMark};

const APPENDED_LIMIT: u64 = 16 << 20;

pub(crate) struct Probe {
    pub session: SessionId,
    pub generation: NativeId,
    pub token: Option<NativeId>,
    home: TargetPath,
    scope: QuotaScope,
    external: NativeId,
    mark: Option<SessionMark>,
}

pub(crate) enum Finding {
    Marked(SessionMark),
    Missing,
    Unchanged,
    Continued,
}

impl Probe {
    pub(crate) fn new(wait: &Interruption, home: &str, token: Option<NativeId>) -> Self {
        let mark = token.as_ref().and(wait.mark.clone());
        Self { session: wait.session, generation: wait.generation.clone(), token, home: TargetPath { target: wait.scope.target.clone(), path: home.into() }, scope: wait.scope.clone(), external: wait.external.clone(), mark }
    }

    pub(crate) fn run(&self, port: &dyn WorkPort, cancel: &Cancellation) -> Result<Finding> {
        let found = Roots::for_login(self.home.clone(), &self.scope).and_then(|roots| match &self.mark {
            Some(mark) => roots.continued(port, cancel, mark).map(|continued| if continued { Finding::Continued } else { Finding::Unchanged }),
            None => roots.mark(port, cancel, &self.external).map(|mark| mark.map_or(Finding::Missing, Finding::Marked)),
        });
        match found {
            Err(Error::Cancelled) => Err(Error::Cancelled),
            Err(_) if self.mark.is_some() => Ok(Finding::Continued),
            Err(_) => Ok(Finding::Missing),
            found => found,
        }
    }
}

impl Roots {
    fn for_login(home: TargetPath, scope: &QuotaScope) -> Result<Self> {
        let mut roots = Self::new(home.clone(), scope.provider)?;
        if let Some(directory) = scope.config_dir() {
            roots.root.path = format!("{}/{directory}", home.path.trim_end_matches(['/', '\\'])).into();
        }
        Ok(roots)
    }

    fn mark(&self, port: &dyn WorkPort, cancel: &Cancellation, session: &NativeId) -> Result<Option<SessionMark>> {
        let suffix = self.format.suffix(session.as_str());
        let listing = self.scan_matching(port, cancel, Some(&suffix))?;
        let [row] = listing.rows.as_slice() else { return Ok(None) };
        let Some(relative) = row.file.path.strip_prefix(self.root.path.as_ref()).and_then(|s| s.strip_prefix('/')) else { return Ok(None) };
        let size = self.verify(port, cancel, relative, false)?.size;
        Ok(Some(SessionMark { relative: relative.to_owned(), size }))
    }

    fn continued(&self, port: &dyn WorkPort, cancel: &Cancellation, mark: &SessionMark) -> Result<bool> {
        if !self.format.discover(&mark.relative, false) {
            return Err(Error::InvalidData);
        }
        let size = self.verify(port, cancel, &mark.relative, false)?.size;
        if size == mark.size {
            return Ok(false);
        }
        if size < mark.size || size - mark.size > APPENDED_LIMIT {
            return Ok(true);
        }
        let file = self.file(&mark.relative);
        let mut appended = Vec::new();
        while mark.size + (appended.len() as u64) < size {
            cancel.check()?;
            let offset = mark.size + appended.len() as u64;
            let Reply::Bytes { bytes, .. } = port.request(&file.target, Request::Read { path: file.path.to_string(), offset, limit: CHUNK }, cancel)? else { return Err(Error::InvalidData) };
            if bytes.0.is_empty() {
                return Err(Error::InvalidData);
            }
            appended.extend_from_slice(&bytes.0);
        }
        let mut parser = self.format.preview(file, self.profile, size);
        for line in appended.split_inclusive(|c| *c == b'\n') {
            parser.line(line).map_err(parse_error)?;
        }
        Ok(parser.has_prompt())
    }
}
