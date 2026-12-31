use super::*;
use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};
use syntra_core::records::Project;

struct Entry {
    root: Option<PathBuf>,
    has_icon: bool,
    archived: bool,
    saved: Option<Arc<Saved>>,
    pending: usize,
    settled: bool,
    due: Option<Instant>,
    edited: bool,
}

#[derive(Default)]
pub(in crate::runtime) struct Monitor {
    entries: HashMap<ProjectId, Entry>,
    due: BTreeSet<(Instant, ProjectId)>,
}

impl Monitor {
    pub(in crate::runtime) fn new(projects: &[Project], now: Instant) -> Self {
        let mut monitor = Self::default();
        for project in projects {
            monitor.track(project, now);
        }
        monitor
    }

    fn schedule(&mut self, id: ProjectId, at: Option<Instant>) {
        let Some(entry) = self.entries.get_mut(&id) else { return };
        if let Some(old) = entry.due.take() {
            self.due.remove(&(old, id));
        }
        if let Some(at) = at.filter(|_| !entry.archived && entry.root.is_some() && !entry.saved.as_ref().is_some_and(|s| s.external)) {
            entry.due = Some(at);
            self.due.insert((at, id));
        }
    }

    pub(in crate::runtime) fn track(&mut self, project: &Project, now: Instant) {
        let id = project.id;
        let root = project.workspaces.first().filter(|w| w.root.target.is_local()).map(|w| PathBuf::from(w.root.path.as_ref()));
        if let Some(entry) = self.entries.get_mut(&id) {
            entry.has_icon = project.has_icon;
            if entry.archived == project.archived && entry.root == root {
                return;
            }
            entry.archived = project.archived;
            if entry.root != root {
                entry.root = root;
                entry.saved = None;
            }
        } else {
            self.entries.insert(id, Entry { root, archived: project.archived, has_icon: project.has_icon, saved: None, pending: 0, settled: false, due: None, edited: false });
        }
        self.schedule(id, Some(now + Duration::from_millis(220)));
    }

    pub(in crate::runtime) fn saved_icon(&mut self, id: ProjectId, has_icon: bool) {
        if let Some(entry) = self.entries.get_mut(&id) {
            entry.has_icon = has_icon;
        }
    }

    pub(in crate::runtime) fn archive(&mut self, id: ProjectId, archived: bool, now: Instant) {
        let Some(entry) = self.entries.get_mut(&id) else { return };
        if entry.archived != archived {
            entry.archived = archived;
            self.schedule(id, Some(now + Duration::from_millis(220)));
        }
    }

    pub(in crate::runtime) fn remove(&mut self, id: ProjectId) {
        self.schedule(id, None);
        self.entries.remove(&id);
    }

    pub(in crate::runtime) fn restored(&self, id: ProjectId) -> bool {
        self.entries.get(&id).is_some_and(|entry| !entry.edited)
    }

    pub(in crate::runtime) fn deadline(&self) -> Option<Instant> {
        self.due.first().map(|(at, _)| *at)
    }

    pub(in crate::runtime) fn next(&mut self, now: Instant) -> Option<ProjectId> {
        let &(at, id) = self.due.first()?;
        if at > now {
            return None;
        }
        self.schedule(id, None);
        Some(id)
    }

    pub(in crate::runtime) fn task(&mut self, id: ProjectId, automatic: bool, choices: bool) -> Task {
        if !choices {
            self.schedule(id, None);
        }
        let entry = self.entries.get_mut(&id);
        if let Some(entry) = entry {
            Task { root: entry.root.clone(), has_icon: entry.has_icon, cached: entry.saved.clone(), automatic, settled: entry.settled }
        } else {
            Task { root: None, has_icon: false, cached: None, automatic, settled: false }
        }
    }

    pub(in crate::runtime) fn finish(&mut self, id: ProjectId, out: Outcome, now: Instant) -> (Option<Write>, Option<Update>) {
        let source = out.notify.then(|| Update::IconSource { project: id, info: out.saved.info.clone() });
        if let Some(entry) = self.entries.get_mut(&id) {
            entry.saved = Some(out.saved);
            entry.settled = out.changed;
            if out.write.is_some() {
                entry.edited = true;
                entry.pending += 1;
                entry.has_icon = entry.saved.as_ref().is_some_and(|s| s.info.is_some());
            }
            if entry.pending == 0 {
                self.schedule(id, Some(now + if out.changed { Duration::from_millis(350) } else { Duration::from_secs(3) }));
            }
        }
        (out.write, source)
    }

    pub(in crate::runtime) fn failed(&mut self, id: ProjectId, now: Instant) {
        self.schedule(id, Some(now + Duration::from_secs(5)));
    }

    pub(in crate::runtime) fn written(&mut self, id: ProjectId, success: bool, now: Instant) {
        if let Some(entry) = self.entries.get_mut(&id) {
            entry.pending = entry.pending.saturating_sub(1);
            if entry.pending != 0 {
                return;
            }
            entry.settled = false;
            if !success {
                entry.saved = None;
                entry.has_icon = true;
            }
        }
        self.schedule(id, Some(now + Duration::from_secs(3)));
    }
}
