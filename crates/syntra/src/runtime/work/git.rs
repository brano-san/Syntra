use super::*;

const COALESCE: Duration = Duration::from_millis(150);
const POLL: Duration = Duration::from_millis(750);
const BACKOFF: Duration = Duration::from_secs(15);
const MAX_ROOTS: usize = 64;

#[derive(Default)]
pub(super) struct Monitor {
    roots: Vec<TargetPath>,
    untracked: bool,
    pub(super) known: HashMap<TargetPath, u64>,
    pub(super) refresh: HashSet<TargetPath>,
    latest: HashMap<TargetPath, Arc<syntra_core::git::GitStats>>,
    due: HashMap<Target, Instant>,
    active: Option<(Target, Vec<TargetPath>)>,
}

impl Pool {
    pub(in crate::runtime) fn cancel_turn_git(&self, pending: &Pending) {
        if let MediaPreparation::Reading(job) = pending.media {
            if let Some((_, cancel, _)) = self.pending.get(&job) {
                cancel.cancel();
            }
        }
        if let GitPreparation::Reading { job, .. } = pending.git {
            if let Some((_, cancel, _)) = self.pending.get(&job) {
                cancel.cancel();
            }
        }
    }

    pub(in crate::runtime) fn git_activity(&mut self, root: &TargetPath) {
        if self.git.roots.contains(root) {
            self.git.refresh.insert(root.clone());
        }
    }

    pub(in crate::runtime) fn prepare_turn_git(&mut self, id: SessionId, connection: ConnectionId, root: &TargetPath) -> Option<u64> {
        let effect = Effect::ReadGit { request: self.next + 1, root: root.clone(), query: syntra_core::git::GitQuery::TurnStart };
        self.queue_with_check(effect, None, std::slice::from_ref(&root.target), Some(Check::TurnStart(id, connection))).ok()?;
        Some(self.next)
    }

    pub(in crate::runtime) fn git_base(&self, root: &TargetPath) -> Option<Arc<syntra_core::git::GitStats>> {
        self.git.latest.get(root).cloned()
    }
}

impl Engine {
    pub(in crate::runtime) fn watch_git(&mut self, mut roots: Vec<TargetPath>, include_untracked: bool) {
        let mut unique = HashSet::new();
        roots.retain(|root| root.path.len() <= 8192 && unique.len() < MAX_ROOTS && unique.insert(root.clone()));
        if self.pool.git.roots == roots && self.pool.git.untracked == include_untracked {
            return;
        }
        self.pool.cancel(Key::Git);
        let git = &mut self.pool.git;
        git.active = None;
        git.known.retain(|root, _| unique.contains(root) && git.untracked == include_untracked);
        git.refresh.retain(|root| unique.contains(root));
        git.latest.retain(|root, _| git.known.contains_key(root));
        for root in git.roots.iter().chain(&roots) {
            if root.target.is_local() || self.hosts.get(&root.target).is_some_and(|host| host.ready) {
                git.due.insert(root.target.clone(), self.now + COALESCE);
            }
        }
        git.roots = roots;
        git.untracked = include_untracked;
    }

    pub(in crate::runtime) fn git_connection(&mut self, target: &Target, ready: bool) {
        if self.closing.is_some() || !self.pool.git.roots.iter().any(|root| root.target == *target) {
            return;
        }
        if self.pool.git.active.as_ref().is_some_and(|(active, _)| active == target) {
            self.pool.cancel(Key::Git);
            self.pool.git.active = None;
        }
        let git = &mut self.pool.git;
        if ready || target.is_local() {
            git.due.insert(target.clone(), self.now + COALESCE);
        } else {
            git.due.remove(target);
            let offline: Vec<_> = git.known.keys().filter(|root| root.target == *target).cloned().collect();
            git.known.retain(|root, _| root.target != *target);
            git.latest.retain(|root, _| root.target != *target);
            for root in offline {
                self.emit(Update::Git { root, stats: None });
            }
        }
    }

    fn pending_heads(&self) -> impl Iterator<Item = (SessionId, Instant)> + '_ {
        self.sessions.iter().filter_map(|(&id, session)| match session.pending.as_ref()?.git {
            GitPreparation::Reading { deadline, .. } => Some((id, deadline)),
            _ => None,
        })
    }

    pub(in crate::runtime) fn expire_turn_git(&mut self) {
        let due: Vec<_> = self.pending_heads().filter_map(|(id, deadline)| (!self.settings.git_turns || self.now >= deadline).then_some(id)).collect();
        for id in due {
            if let Some(pending) = self.sessions.get_mut(&id).and_then(|s| s.pending.as_mut()) {
                self.pool.cancel_turn_git(pending);
                pending.git = GitPreparation::Done(None);
                self.dispatch(id);
            }
        }
    }

    pub(in crate::runtime) fn git_deadline(&self) -> Option<Instant> {
        let git = &self.pool.git;
        let poll = if git.active.is_none() { git.due.values().copied().min() } else { None };
        if !self.settings.git_turns {
            return poll;
        }
        self.pending_heads().map(|(_, deadline)| deadline).chain(poll).min()
    }

    pub(in crate::runtime) fn poll_git(&mut self) {
        let git = &mut self.pool.git;
        if git.active.is_some() {
            return;
        }
        let Some((target, _)) = git.due.iter().filter(|(_, when)| **when <= self.now).min_by_key(|(_, when)| **when) else { return };
        let target = target.clone();
        git.due.remove(&target);
        let roots: Vec<_> = git.roots.iter().filter(|root| root.target == target).cloned().collect();
        let effect = Effect::WatchGit { roots: roots.clone(), include_untracked: git.untracked };
        git.active = Some((target.clone(), roots));
        if self.pool.queue(effect, None, &[target]).is_err() {
            self.git_reply(None);
        }
    }

    pub(super) fn git_reply(&mut self, reply: Option<Reply>) {
        let git = &mut self.pool.git;
        let Some((target, roots)) = git.active.take() else { return };
        if roots.is_empty() {
            return;
        }
        match reply {
            Some(Reply::GitChanges { index, revision, stats }) if (index as usize) < roots.len() => {
                let root = roots[index as usize].clone();
                git.known.insert(root.clone(), revision);
                git.due.insert(target, self.now + Duration::from_millis(20));
                let stats = stats.map(Arc::new);
                if let Some(stats) = &stats {
                    git.latest.insert(root.clone(), stats.clone());
                } else {
                    git.latest.remove(&root);
                }
                self.emit(Update::Git { root, stats });
            }
            Some(Reply::GitIdle) => {
                git.due.insert(target, self.now + POLL);
            }
            _ => {
                git.due.insert(target, self.now + BACKOFF);
                let stale: Vec<_> = roots.into_iter().filter(|root| git.known.remove(root).is_some()).collect();
                git.latest.retain(|root, _| git.known.contains_key(root));
                for root in stale {
                    self.emit(Update::Git { root, stats: None });
                }
            }
        }
    }
}
