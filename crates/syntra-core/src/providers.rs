use crate::command::{AgentCommand, PermissionMode, ProviderSettings};
use crate::event::{ModelInfo, ProviderKind};
use crate::records::{ProjectModel, SessionMeta, Settings};
use serde::{Deserialize, Serialize};

#[cfg(test)]
mod tests;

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

const RECOMMENDATIONS_V1: [&str; 2] = ["Opus 5.6", "GPT-6.3 Astra"];

impl ModelInfo {
    pub fn normalize(rows: Vec<Self>) -> Vec<Self> {
        let mut result: Vec<Self> = Vec::new();
        let mut indexes = std::collections::HashMap::<String, usize>::new();
        for mut row in rows {
            if row.id.trim().is_empty() || row.id.chars().any(char::is_control) {
                continue;
            }
            row.aliases.retain(|a| !a.is_empty() && *a != row.id && a != "default");
            if let Some(i) = indexes.get(&row.id) {
                let prior = &mut result[*i];
                if prior.is_default && !row.is_default {
                    std::mem::swap(prior, &mut row);
                }
                prior.is_default |= row.is_default;
                prior.aliases.extend(row.aliases);
                prior.aliases.sort();
                prior.aliases.dedup();
            } else {
                indexes.insert(row.id.clone(), result.len());
                result.push(row);
            }
        }
        result
    }

    pub fn flagged_default(models: &[Self]) -> Option<&Self> {
        models.iter().find(|m| m.is_default || m.id == "default")
    }

    pub fn lookup<'a>(models: &'a [Self], id: Option<&str>) -> Option<&'a Self> {
        let Some(id) = id.filter(|s| *s != "default") else {
            return Self::flagged_default(models).or_else(|| (models.len() == 1).then(|| &models[0]));
        };
        if let Some(exact) = models.iter().find(|m| m.id == id) {
            return Some(exact);
        }
        let mut matches = models.iter().filter(|m| m.aliases.iter().any(|a| a == id));
        let only = matches.next()?;
        matches.next().is_none().then_some(only)
    }
}

impl ProviderKind {
    pub fn has_local_history(self) -> bool {
        use crate::event::AcpAgent;
        matches!(self, Self::Claude | Self::Codex | Self::ZCode | Self::Antigravity | Self::Acp(AcpAgent::OpenCode | AcpAgent::Qwen | AcpAgent::Kimi | AcpAgent::Vibe))
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Codex => "Codex",
            Self::ZCode => self.label(),
            Self::Antigravity => self.label(),
            Self::Acp(a) => a.label(),
        }
    }

    pub fn login_args(self) -> &'static str {
        match self {
            Self::Claude => "auth login",
            Self::Codex | Self::ZCode | Self::Antigravity | Self::Kimi => "login",
            Self::Qwen => "",
            Self::Acp(crate::event::AcpAgent::OpenCode) => "auth login",
            Self::Acp(_) => "--help",
        }
    }

    pub fn install_command(self) -> Option<&'static str> {
        match self {
            Self::Claude => Some("npm install -g @anthropic-ai/claude-code@latest"),
            Self::Codex => Some("npm install -g @openai/codex"),
            Self::Qwen => Some("npm install -g @qwen-code/qwen-code@latest"),
            Self::Kimi => Some("npm install -g @moonshot-ai/kimi-code@latest"),
            Self::ZCode | Self::Antigravity | Self::Acp(_) => None,
        }
    }

    pub fn winget_command(self) -> Option<&'static str> {
        match self {
            Self::Claude => Some("winget install --id Anthropic.ClaudeCode -e"),
            Self::Codex => Some("winget install --id OpenAI.Codex -e"),
            Self::Kimi => Some("winget install --id MoonshotAI.KimiCodeCLI -e"),
            Self::ZCode | Self::Antigravity | Self::Acp(_) => None,
        }
    }

    pub fn suggested_model(self) -> &'static str {
        match self {
            Self::Claude => RECOMMENDATIONS_V1[0],
            Self::Codex => RECOMMENDATIONS_V1[1],
            Self::ZCode | Self::Antigravity | Self::Acp(_) => "",
        }
    }

    pub fn supports_permission(self, permission: PermissionMode) -> bool {
        if self == Self::Qwen {
            return matches!(permission, PermissionMode::Ask | PermissionMode::Plan);
        }
        if self == Self::Antigravity {
            return matches!(permission, PermissionMode::Ask | PermissionMode::Plan | PermissionMode::AcceptEdits | PermissionMode::Auto);
        }
        if self == Self::Kimi {
            return matches!(permission, PermissionMode::Ask | PermissionMode::Plan | PermissionMode::Auto | PermissionMode::Full);
        }
        if permission == PermissionMode::Auto {
            return false;
        }
        if self.uses_cli_policy() {
            return permission == PermissionMode::Ask;
        }
        !matches!((self, permission), (Self::Claude | Self::ZCode, PermissionMode::ReadOnly))
    }

    pub fn switched_access(self, current: PermissionMode, inherited_full: bool) -> PermissionMode {
        let negotiated = self == Self::Antigravity && current != PermissionMode::Full;
        if self.uses_cli_policy() && !negotiated || current == PermissionMode::Full && !inherited_full {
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
        if self.suggested_model().is_empty() {
            return None;
        }
        let normalize = |value: &str| {
            let lower = value.trim().to_ascii_lowercase();
            let text = lower.strip_prefix("default (").and_then(|v| v.strip_suffix(')')).unwrap_or(&lower);
            let text = text.strip_prefix("claude ").or_else(|| text.strip_prefix("claude-")).unwrap_or(text);
            text.split(|c: char| !c.is_ascii_alphanumeric()).filter(|v| !v.is_empty()).collect::<Vec<_>>().join(" ")
        };
        let expected = normalize(self.suggested_model());
        let mut matches = models.iter().filter(|m| !m.unavailable && !m.id.is_empty() && m.id != "default" && (normalize(&m.id) == expected || normalize(&m.label) == expected));
        let first = matches.next()?;
        matches.all(|m| m.id == first.id).then_some(first)
    }
}

impl Settings {
    pub fn enabled_providers(&self) -> impl Iterator<Item = ProviderKind> + Clone + '_ {
        ProviderKind::ALL.into_iter().filter(|p| self.enabled(*p)).chain(self.acp.iter().copied().map(ProviderKind::Acp).filter(|p| p.uses_acp()))
    }

    pub fn check_provider_updates(&self) -> bool {
        self.provider_updates.unwrap_or(self.auto_updates)
    }

    pub fn quota_providers(&self) -> impl Iterator<Item = ProviderKind> + Clone + '_ {
        [ProviderKind::Claude, ProviderKind::Codex, ProviderKind::Antigravity].into_iter().filter(|p| self.enabled(*p))
    }

    pub fn preferred_provider(&self) -> Option<ProviderKind> {
        self.enabled(self.preferred).then_some(self.preferred).or_else(|| self.enabled_providers().next())
    }

    pub fn toggle_provider(&mut self, provider: ProviderKind) {
        let enabled = match provider {
            ProviderKind::Claude => &mut self.claude,
            ProviderKind::Codex => &mut self.codex,
            ProviderKind::ZCode => &mut self.zcode,
            ProviderKind::Antigravity => &mut self.antigravity,
            ProviderKind::Acp(agent) => {
                if !self.acp.remove(&agent) {
                    self.acp.insert(agent);
                }
                return;
            }
        };
        *enabled = !*enabled;
    }

    pub fn allows_command(&self, provider: ProviderKind, command: &AgentCommand) -> bool {
        self.enabled(provider) || matches!(command, AgentCommand::Interrupt { .. } | AgentCommand::StopWorkers { .. } | AgentCommand::ResolveApproval { .. })
    }

    pub fn defaults(&self, provider: ProviderKind) -> ProviderDefaults {
        self.provider_defaults.get(&provider).cloned().unwrap_or_else(|| if provider.suggested_model().is_empty() { ProviderDefaults { model: DefaultModel::Provider, effort: None } } else { ProviderDefaults::default() })
    }

    pub fn suggestion_missing(&self, provider: ProviderKind, models: &[ModelInfo]) -> bool {
        !models.is_empty() && self.defaults(provider).model == DefaultModel::Suggested && provider.suggestion(models).is_none()
    }

    pub fn project_model(&self, meta: &SessionMeta) -> Option<&ProjectModel> {
        self.project_models.iter().find(|rule| rule.applies_to(meta))
    }

    pub fn for_project(&self, meta: &SessionMeta, models: &[ModelInfo]) -> ProviderSettings {
        let Some(rule) = self.project_model(meta) else { return self.for_new_chat(meta.provider, models) };
        let profile = ProviderDefaults { model: DefaultModel::Id(rule.model.clone()), effort: rule.effort.clone() };
        self.initial_settings(meta.provider, profile, models)
    }

    pub fn for_new_chat(&self, provider: ProviderKind, models: &[ModelInfo]) -> ProviderSettings {
        self.initial_settings(provider, self.defaults(provider), models)
    }

    fn initial_settings(&self, provider: ProviderKind, profile: ProviderDefaults, models: &[ModelInfo]) -> ProviderSettings {
        let mut settings = ProviderSettings {
            opencode_agent: None,
            resume_window: None,
            awaiting_catalog: !matches!(profile.model, DefaultModel::Provider),
            model: match profile.model {
                DefaultModel::Id(id) => Some(id),
                _ => None,
            },
            effort: profile.effort,
            permissions: provider.switched_access(self.default_access.into(), true),
            fast: false,
        };
        settings.resolve_model(provider, models);
        settings.pin_opencode_default(provider, models);
        settings
    }
}

impl ProviderSettings {
    pub fn pin_opencode_default(&mut self, provider: ProviderKind, models: &[ModelInfo]) -> bool {
        if !provider.is_opencode() || self.awaiting_catalog || self.model.is_some() {
            return false;
        }
        let mut defaults = models.iter().filter(|model| model.is_default && !model.unavailable && model.id.contains('/'));
        let Some(model) = defaults.next() else { return false };
        if defaults.next().is_some() {
            return false;
        }
        self.model = Some(model.id.clone());
        true
    }

    pub fn resolve_model(&mut self, provider: ProviderKind, models: &[ModelInfo]) -> bool {
        if !self.awaiting_catalog {
            return false;
        }
        let requested = match &self.model {
            Some(id) => ModelInfo::lookup(models, Some(id)).filter(|m| !m.unavailable),
            None => provider.suggestion(models),
        };
        if let Some(model) = requested {
            self.model = Some(model.id.clone());
            self.awaiting_catalog = false;
            return true;
        }
        if self.model.is_some() || provider.uses_cli_policy() {
            return false;
        }
        let Some(model) = ModelInfo::flagged_default(models).filter(|m| !m.unavailable) else { return false };
        self.model = (model.id != "default").then(|| model.id.clone());
        self.awaiting_catalog = false;
        if !self.available(models) {
            self.effort = None;
        }
        true
    }

    pub fn available(&self, models: &[ModelInfo]) -> bool {
        if self.awaiting_catalog {
            return false;
        }
        let selected = ModelInfo::lookup(models, self.model.as_deref()).filter(|m| !m.unavailable);
        selected.map_or_else(|| self.model.is_none() && self.effort.is_none() && !self.fast, |m| (!self.fast || m.supports_fast) && self.effort.as_deref().is_none_or(|v| v == "default" || m.efforts.iter().any(|e| e == v) || m.default_effort.as_deref() == Some(v)))
    }
}
