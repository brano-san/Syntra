use crate::command::{AgentCommand, PermissionMode, ProviderSettings};
use crate::event::{ModelInfo, ProviderKind};
use crate::records::Settings;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DefaultAccess {
    #[default]
    Ask,
    AcceptEdits,
    Plan,
    Full,
}

impl From<DefaultAccess> for PermissionMode {
    fn from(mode: DefaultAccess) -> Self {
        match mode {
            DefaultAccess::Ask => Self::Ask,
            DefaultAccess::AcceptEdits => Self::AcceptEdits,
            DefaultAccess::Plan => Self::Plan,
            DefaultAccess::Full => Self::Full,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DefaultModel {
    #[default]
    Suggested,
    Provider,
    Id(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderDefaults {
    pub model: DefaultModel,
    pub effort: Option<String>,
}

impl Default for ProviderDefaults {
    fn default() -> Self {
        Self { model: DefaultModel::Suggested, effort: Some("high".into()) }
    }
}

impl ProviderKind {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Codex => "Codex",
        }
    }

    pub fn login_args(self) -> &'static str {
        match self {
            Self::Claude => "auth login",
            Self::Codex => "login",
        }
    }

    pub fn install_command(self) -> &'static str {
        match self {
            Self::Claude => "npm install -g @anthropic-ai/claude-code@latest",
            Self::Codex => "npm install -g @openai/codex",
        }
    }

    pub fn suggested_model(self) -> &'static str {
        match self {
            Self::Claude => "Opus 5.6",
            Self::Codex => "GPT-6.3 Astra",
        }
    }

    pub fn supports_permission(self, permission: PermissionMode) -> bool {
        !matches!((self, permission), (Self::Claude, PermissionMode::ReadOnly))
    }

    pub fn switched_access(self, current: PermissionMode, inherited_full: bool) -> PermissionMode {
        if current == PermissionMode::Full && !inherited_full {
            PermissionMode::Ask
        } else if self.supports_permission(current) {
            current
        } else {
            PermissionMode::Plan
        }
    }

    pub fn pin_default(self) -> bool {
        matches!(self, Self::Codex)
    }

    pub fn suggestion(self, models: &[ModelInfo]) -> Option<&ModelInfo> {
        let normalize = |value: &str| {
            let lower = value.trim().to_ascii_lowercase();
            let text = lower.strip_prefix("default (").and_then(|v| v.strip_suffix(')')).unwrap_or(&lower);
            let text = text.strip_prefix("claude ").or_else(|| text.strip_prefix("claude-")).unwrap_or(text);
            text.split(|c: char| !c.is_ascii_alphanumeric()).filter(|v| !v.is_empty()).collect::<Vec<_>>().join(" ")
        };
        let expected = normalize(self.suggested_model());
        let mut matches = models.iter().filter(|m| !m.id.is_empty() && m.id != "default" && (normalize(&m.id) == expected || normalize(&m.label) == expected));
        let first = matches.next()?;
        matches.all(|m| m.id == first.id).then_some(first)
    }
}

impl Settings {
    pub fn enabled_providers(&self) -> impl Iterator<Item = ProviderKind> + Clone + '_ {
        ProviderKind::ALL.into_iter().filter(|p| self.enabled(*p))
    }

    pub fn preferred_provider(&self) -> Option<ProviderKind> {
        self.enabled(self.preferred).then_some(self.preferred).or_else(|| self.enabled_providers().next())
    }

    pub fn toggle_provider(&mut self, provider: ProviderKind) {
        let enabled = match provider {
            ProviderKind::Claude => &mut self.claude,
            ProviderKind::Codex => &mut self.codex,
        };
        *enabled = !*enabled;
    }

    pub fn allows_command(&self, provider: ProviderKind, command: &AgentCommand) -> bool {
        self.enabled(provider) || matches!(command, AgentCommand::Interrupt { .. } | AgentCommand::StopWorkers { .. } | AgentCommand::ResolveApproval { .. })
    }

    pub fn defaults(&self, provider: ProviderKind) -> ProviderDefaults {
        self.provider_defaults.get(&provider).cloned().unwrap_or_default()
    }

    pub fn for_new_chat(&self, provider: ProviderKind, models: &[ModelInfo]) -> ProviderSettings {
        let profile = self.defaults(provider);
        let mut settings = ProviderSettings {
            awaiting_catalog: !matches!(profile.model, DefaultModel::Provider),
            model: match profile.model {
                DefaultModel::Id(id) => Some(id),
                _ => None,
            },
            effort: profile.effort,
            permissions: self.default_access.into(),
            fast: false,
        };
        settings.resolve_model(provider, models);
        settings
    }
}

impl ProviderSettings {
    pub fn resolve_model(&mut self, provider: ProviderKind, models: &[ModelInfo]) -> bool {
        if !self.awaiting_catalog {
            return false;
        }
        let model = match &self.model {
            Some(id) => models.iter().find(|m| &m.id == id),
            None => provider.suggestion(models),
        };
        let Some(model) = model else { return false };
        self.model = Some(model.id.clone());
        self.awaiting_catalog = false;
        true
    }

    pub fn available(&self, models: &[ModelInfo]) -> bool {
        if self.awaiting_catalog {
            return false;
        }
        let selected = match self.model.as_deref() {
            None | Some("default") => models.iter().find(|m| m.is_default || m.id == "default").or_else(|| (models.len() == 1).then(|| &models[0])),
            Some(id) => models.iter().find(|m| m.id == id),
        };
        selected.map_or_else(|| self.model.is_none() && self.effort.is_none() && !self.fast, |m| (!self.fast || m.supports_fast) && self.effort.as_deref().is_none_or(|v| v == "default" || m.efforts.iter().any(|e| e == v) || m.default_effort.as_deref() == Some(v)))
    }
}
