use super::*;
use syntra_core::records::ProjectSkills;

#[derive(Default)]
pub(super) struct State {
    asked: HashMap<SessionId, TargetPath>,
    found: HashMap<SessionId, ProjectSkills>,
}

impl State {
    pub(super) fn found(&mut self, session: SessionId, found: ProjectSkills) {
        if self.asked.get(&session).is_some_and(|root| root.target == found.root.target && root.path.starts_with(found.root.path.as_ref())) {
            self.found.insert(session, found);
        }
    }
}

fn waits(c: &Chat) -> bool {
    c.meta.provider.loads_project_skills() && c.status.connection.is_none()
}

impl App {
    pub(super) fn look_for_skills(&mut self) {
        let chats = &self.chats;
        self.skills.asked.retain(|id, root| chats.get(id).is_some_and(|c| waits(c) && c.meta.root == *root));
        let asked = &self.skills.asked;
        self.skills.found.retain(|id, _| asked.contains_key(id));
        let wanted: Vec<_> = self
            .visible_session_ids()
            .filter(|id| !asked.contains_key(id))
            .filter_map(|id| self.chats.get(&id))
            .filter(|c| {
                let target = &c.meta.root.target;
                let online = self.hosts.get(target).map_or(target.is_local(), |status| matches!(status, HostStatus::Ready(_)));
                waits(c) && online && !c.meta.root.path.is_empty() && self.settings.enabled(c.meta.provider) && self.targets.contains(target)
            })
            .map(|c| (c.meta.id, c.meta.root.clone()))
            .collect();
        for (session, root) in wanted {
            self.skills.asked.insert(session, root.clone());
            self.effects.push(Effect::ProjectSkills { session, root });
        }
    }

    pub(super) fn skills_warning(&self, c: &Chat) -> Option<(String, String)> {
        let found = self.skills.found.get(&c.meta.id).filter(|_| waits(c) && c.scope == Scope::Foreground && self.settings.enabled(c.meta.provider))?;
        let added = self.settings.unknown_skills(found);
        (!added.is_empty()).then(|| (ProjectSkills::warning(&added, c.meta.provider.label(), false, self.lang().0), found.places()))
    }
}
