use super::*;

pub(super) struct Dialect {
    names: &'static [(&'static str, PermissionMode)],
    agent_plans: bool,
}

pub(super) static ANTIGRAVITY: Dialect = Dialect { names: &[("default", PermissionMode::Ask), ("accept-edits", PermissionMode::AcceptEdits), ("auto", PermissionMode::Auto), ("plan", PermissionMode::Plan)], agent_plans: false };

pub(super) static KIMI: Dialect = Dialect { names: &[("default", PermissionMode::Ask), ("plan", PermissionMode::Plan), ("yolo", PermissionMode::Auto), ("auto", PermissionMode::Full)], agent_plans: true };

fn freedom(mode: PermissionMode) -> Option<u8> {
    match mode {
        PermissionMode::Plan => Some(0),
        PermissionMode::Ask => Some(1),
        PermissionMode::AcceptEdits => Some(2),
        PermissionMode::Auto => Some(3),
        PermissionMode::ReadOnly | PermissionMode::Full => None,
    }
}

pub(super) fn within(mode: PermissionMode, granted: PermissionMode) -> bool {
    mode == granted || matches!((freedom(mode), freedom(granted)), (Some(mode), Some(granted)) if mode < granted)
}

impl Dialect {
    fn parse(&self, id: &str) -> Option<PermissionMode> {
        self.names.iter().find_map(|(name, mode)| (*name == id).then_some(*mode))
    }

    pub(super) fn wire(&self, mode: PermissionMode) -> Result<&'static str, &'static str> {
        self.names.iter().find_map(|(name, known)| (*known == mode).then_some(*name)).ok_or(ACCESS)
    }

    pub(super) fn changes_during_turn(&self) -> bool {
        self.agent_plans
    }

    pub(super) fn read(&self, v: &Value) -> Result<Modes, &'static str> {
        let mut selects = items(&v["configOptions"]).iter().filter(|c| c["id"] == "mode" || c["category"] == "mode");
        let legacy = &v["modes"];
        let (config, current, options) = if let Some(select) = selects.next() {
            if selects.next().is_some() || select["type"] != "select" || select["id"] != "mode" {
                return Err(ACCESS);
            }
            let current = field(select, "currentValue");
            if legacy.get("currentModeId").is_some_and(|id| id != current) {
                return Err(ACCESS);
            }
            let values = config::options(select).map(|o| field(o, "value")).take(65).collect::<Vec<_>>();
            (Some("mode".into()), current, values)
        } else if legacy.is_object() {
            let values = items(&legacy["availableModes"]).iter().take(65).map(|o| field(o, "id")).collect();
            (None, field(legacy, "currentModeId"), values)
        } else {
            return Ok(Modes::default());
        };
        let current = self.parse(current).ok_or(ACCESS)?;
        let choices = options.iter().filter_map(|s| self.parse(s)).collect::<Vec<_>>();
        if options.len() > 64 || !choices.contains(&current) || choices.iter().enumerate().any(|(i, m)| choices[..i].contains(m)) {
            return Err(ACCESS);
        }
        Ok(Modes { choices, current, config })
    }

    pub(super) fn changed(&self, modes: &Modes, id: &str) -> Option<PermissionMode> {
        self.parse(id).filter(|m| modes.choices.contains(m))
    }
}

#[derive(Default)]
pub(super) struct Modes {
    pub(super) choices: Vec<PermissionMode>,
    pub(super) current: PermissionMode,
    pub(super) config: Option<String>,
}
