use super::*;

#[derive(Default)]
pub(in crate::acp) struct Modes {
    pub(in crate::acp) choices: Vec<PermissionMode>,
    pub(in crate::acp) current: PermissionMode,
    pub(in crate::acp) config: Option<String>,
}

fn parse(id: &str) -> Option<PermissionMode> {
    match id {
        "default" => Some(PermissionMode::Ask),
        "accept-edits" => Some(PermissionMode::AcceptEdits),
        "auto" => Some(PermissionMode::Auto),
        "plan" => Some(PermissionMode::Plan),
        _ => None,
    }
}

fn freedom(mode: PermissionMode) -> Option<u8> {
    match mode {
        PermissionMode::Plan => Some(0),
        PermissionMode::Ask => Some(1),
        PermissionMode::AcceptEdits => Some(2),
        PermissionMode::Auto => Some(3),
        PermissionMode::ReadOnly | PermissionMode::Full => None,
    }
}

impl Modes {
    pub(in crate::acp) fn within(mode: PermissionMode, granted: PermissionMode) -> bool {
        mode == granted || matches!((freedom(mode), freedom(granted)), (Some(mode), Some(granted)) if mode < granted)
    }

    pub(in crate::acp) fn wire(mode: PermissionMode) -> Result<&'static str, &'static str> {
        match mode {
            PermissionMode::Ask => Ok("default"),
            PermissionMode::AcceptEdits => Ok("accept-edits"),
            PermissionMode::Auto => Ok("auto"),
            PermissionMode::Plan => Ok("plan"),
            _ => Err(ACCESS),
        }
    }

    pub(in crate::acp) fn changed(&self, id: &str) -> Option<PermissionMode> {
        parse(id).filter(|m| self.choices.contains(m))
    }

    pub(in crate::acp) fn read(v: &Value) -> Result<Self, &'static str> {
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
            return Ok(Self::default());
        };
        let current = parse(current).ok_or(ACCESS)?;
        let choices = options.iter().filter_map(|s| parse(s)).collect::<Vec<_>>();
        if options.len() > 64 || !choices.contains(&current) || choices.iter().enumerate().any(|(i, m)| choices[..i].contains(m)) {
            return Err(ACCESS);
        }
        Ok(Self { choices, current, config })
    }
}
