use super::*;

pub(super) struct Catalog {
    cwd: String,
    paths: BTreeMap<String, String>,
    dirty: bool,
}

fn absolute(target: &Target, path: &str) -> bool {
    path.len() <= 4096 && !path.chars().any(char::is_control) && if target.is_local() { std::path::Path::new(path).is_absolute() } else { path.starts_with('/') }
}

fn same(target: &Target, a: &str, b: &str) -> bool {
    if cfg!(windows) && target.is_local() {
        a.replace('/', "\\").eq_ignore_ascii_case(&b.replace('/', "\\"))
    } else {
        a == b
    }
}

fn parse(target: &Target, cwd: &str, value: &Value) -> BTreeMap<String, String> {
    let mut paths = BTreeMap::new();
    let mut conflicts = std::collections::BTreeSet::new();
    let mut budget = 128 * 1024;
    let entries = array(value, "data").iter().take(32).filter(|e| string(e, "cwd").is_some_and(|s| same(target, cwd, s)));
    for skill in entries.flat_map(|e| array(e, "skills")) {
        let (Some(name), Some(path)) = (string(skill, "name"), string(skill, "path")) else { continue };
        if skill["enabled"] != true || name.is_empty() || name.len() > 96 || !name.chars().all(|c| c.is_alphanumeric() || matches!(c, ':' | '_' | '-' | '.')) || crate::credential(name) || !absolute(target, path) {
            continue;
        }
        if let Some(previous) = paths.get(name) {
            if path != previous {
                conflicts.insert(name);
            }
        } else if paths.len() < 256 && name.len() + path.len() <= budget {
            budget -= name.len() + path.len();
            paths.insert(name.to_owned(), path.to_owned());
        }
    }
    for name in conflicts {
        paths.remove(name);
    }
    paths
}

impl Catalog {
    pub(super) fn confirmed(target: &Target, requested: &str, cwd: &str) -> Option<Self> {
        (absolute(target, cwd) && same(target, requested, cwd)).then(|| Self { cwd: cwd.into(), paths: BTreeMap::new(), dirty: false })
    }

    pub(super) fn mention(&self, text: &str) -> Option<Value> {
        let name = text.strip_prefix('$')?.split(char::is_whitespace).next()?;
        let path = self.paths.get(name)?;
        Some(json!({"type":"skill","name":name,"path":path}))
    }

    fn clear(&mut self, session: SessionId, out: &mut Outbox) {
        if !self.paths.is_empty() {
            self.paths.clear();
            out.emit(session, Scope::Foreground, AgentEvent::CommandsListed { names: Vec::new() });
        }
    }
}

impl CodexAdapter {
    pub(super) fn clear_skills(&mut self, out: &mut Outbox) {
        for (&session, state) in &mut self.sessions {
            if let Some(mut catalog) = state.skills.take() {
                catalog.clear(session, out);
            }
        }
        self.pending.retain(|_, p| !matches!(p, Pending::Skills(_)));
    }

    pub(super) fn list_skills(&mut self, session: SessionId, force: bool, out: &mut Outbox) {
        let Some(catalog) = self.sessions.get_mut(&session).and_then(|state| state.skills.as_mut()) else { return };
        if self.account.signed_out {
            return;
        }
        catalog.clear(session, out);
        catalog.dirty = self.pending.values().any(|p| matches!(p, Pending::Skills(id) if *id == session));
        if !catalog.dirty {
            let params = json!({"cwds":[catalog.cwd],"forceReload":force});
            self.call(Pending::Skills(session), "skills/list", params, out);
        }
    }

    pub(super) fn skills_reply(&mut self, session: SessionId, result: &Value, out: &mut Outbox) {
        let Some(catalog) = self.sessions.get_mut(&session).and_then(|state| state.skills.as_mut()) else { return };
        if catalog.dirty {
            self.list_skills(session, true, out);
            return;
        }
        catalog.paths = parse(&self.target, &catalog.cwd, result);
        let names = catalog.paths.keys().map(|name| format!("${name}")).collect();
        out.emit(session, Scope::Foreground, AgentEvent::CommandsListed { names });
    }
}
