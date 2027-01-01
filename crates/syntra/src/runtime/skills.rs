use super::*;
use syntra_core::records::ProjectSkills;
use syntra_host::proto::{Reply, Request};
use work::Cancellation;

const LEVELS: usize = 32;
const LENGTH: usize = 64;

fn parent(path: &str) -> Option<&str> {
    let (head, _) = path.trim_end_matches(['/', '\\']).rsplit_once(['/', '\\'])?;
    (!head.is_empty() && !head.ends_with(':')).then_some(head)
}

fn reply(port: &dyn WorkPort, target: &Target, request: Request, cancel: &Cancellation) -> Result<Option<Reply>> {
    match port.request(target, request, cancel) {
        Ok(reply) => Ok(Some(reply)),
        Err(Error::Host(_)) => cancel.check().map(|_| None),
        Err(error) => Err(error),
    }
}

pub(super) fn find(port: &dyn WorkPort, folder: &TargetPath, cancel: &Cancellation) -> Result<Option<ProjectSkills>> {
    let target = &folder.target;
    let mut project = folder.path.as_ref();
    for path in std::iter::successors(Some(project), |path| parent(path)).take(LEVELS) {
        if reply(port, target, Request::Stat { path: format!("{path}/.git"), base: None }, cancel)?.is_some() {
            project = path;
            break;
        }
    }
    let mut names = Vec::new();
    for skills in ProjectSkills::FOLDERS {
        let Some(Reply::Entries { entries, .. }) = reply(port, target, Request::List { path: format!("{project}/{skills}"), after: None, limit: 256 }, cancel)? else { continue };
        names.extend(entries.into_iter().filter_map(|entry| {
            let name = if entry.directory { entry.name.as_str() } else { entry.name.strip_suffix(".md")? };
            Some(name.chars().filter(|c| !c.is_control()).take(LENGTH).collect::<String>()).filter(|name| !name.is_empty())
        }));
    }
    names.sort_unstable();
    names.dedup();
    names.truncate(ProjectSkills::NAMES);
    Ok((!names.is_empty()).then(|| ProjectSkills { root: TargetPath { target: target.clone(), path: project.into() }, names }))
}

impl Engine {
    pub(super) fn look_for_skills(&mut self, connection: ConnectionId, session: SessionId) {
        let Some(slot) = self.sessions.get_mut(&session).filter(|slot| slot.meta.provider.loads_project_skills() && slot.skills != Some(connection)) else { return };
        slot.skills = Some(connection);
        let root = slot.meta.root.clone();
        self.job(Effect::ProjectSkills { session, root });
    }

    pub(super) fn warn_about_skills(&mut self, session: SessionId, found: ProjectSkills) {
        let home = self.facts.get(&found.root.target).map(|facts| facts.home.replace('\\', "/"));
        if home.is_some_and(|home| home == found.root.path.replace('\\', "/")) {
            return;
        }
        let Some(slot) = self.sessions.get(&session).filter(|slot| slot.connection().is_some()) else {
            self.emit(Update::DraftSkills { session, found });
            return;
        };
        let provider = slot.meta.provider.label();
        let added = self.settings.unknown_skills(&found);
        if added.is_empty() {
            return;
        }
        let text = ProjectSkills::warning(&added, provider, true, self.settings.language.russian(self.russian_system));
        let detail = found.places();
        self.settings.remember_skills(found.clone());
        self.emit(Update::ProjectSkills(found));
        self.apply(session, Scope::Foreground, AgentEvent::Notice { severity: Severity::Warning, text, detail: Some(detail) });
    }
}
