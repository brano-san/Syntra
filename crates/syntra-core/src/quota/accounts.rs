use super::*;

pub const LOGIN_LIMIT: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedLogin {
    pub scope: QuotaScope,
    pub name: String,
    pub preferred: bool,
}

impl crate::records::Settings {
    pub fn default_login(&self, provider: ProviderKind, target: &Target) -> Option<u64> {
        self.logins.iter().find(|p| p.scope.provider == provider && &p.scope.target == target && p.preferred).and_then(|p| p.scope.login)
    }

    pub fn accepts_login(&self, scope: &QuotaScope) -> bool {
        scope.login.is_none() || self.logins.iter().any(|entry| entry.scope == *scope)
    }
}

impl crate::records::SessionMeta {
    pub fn quota_scope(&self) -> QuotaScope {
        QuotaScope { login: self.history.login, provider: self.provider, target: self.root.target.clone() }
    }
}

impl QuotaScope {
    pub fn config_dir(&self) -> Option<String> {
        let id = self.login?;
        let name = match self.provider {
            ProviderKind::Codex => "codex",
            ProviderKind::Claude => "claude",
        };
        Some(format!(".syntra/profiles/{name}-{id:016x}"))
    }

    pub fn home_var(&self) -> &'static str {
        match self.provider {
            ProviderKind::Codex => "CODEX_HOME",
            ProviderKind::Claude => "CLAUDE_CONFIG_DIR",
        }
    }

    pub fn isolated_env(&self, home: &str) -> Option<Vec<(String, Option<String>)>> {
        let dir = self.config_dir()?;
        if home.is_empty() || home.contains('\0') {
            return None;
        }
        let mut env: Vec<_> = self.overrides().iter().map(|name| (name.to_string(), None)).collect();
        env.push((self.home_var().to_string(), Some(format!("{}/{dir}", home.trim_end_matches(['/', '\\'])))));
        Some(env)
    }

    fn overrides(&self) -> &'static [&'static str] {
        match self.provider {
            ProviderKind::Codex => &["OPENAI_API_KEY", "CODEX_API_KEY", "CODEX_ACCESS_TOKEN", "CODEX_AUTH_JSON", "OPENAI_BASE_URL", "OPENAI_ORG_ID", "OPENAI_PROJECT_ID", "CODEX_AMAZON_BEDROCK", "CODEX_GCP"],
            ProviderKind::Claude => &[
                "ANTHROPIC_API_KEY",
                "ANTHROPIC_AUTH_TOKEN",
                "ANTHROPIC_PROFILE",
                "ANTHROPIC_BASE_URL",
                "ANTHROPIC_CONFIG_DIR",
                "CLAUDE_CODE_OAUTH_TOKEN",
                "CLAUDE_CODE_OAUTH_TOKEN_FILE_DESCRIPTOR",
                "CLAUDE_CODE_API_KEY_FILE_DESCRIPTOR",
                "CLAUDE_CODE_USE_BEDROCK",
                "CLAUDE_CODE_USE_VERTEX",
                "CLAUDE_CODE_USE_FOUNDRY",
                "CLAUDE_CODE_USE_GATEWAY",
            ],
        }
    }

    pub fn sign_in_command(&self, powershell: bool) -> String {
        let login = match self.provider {
            ProviderKind::Codex => "codex login",
            ProviderKind::Claude => "claude auth login",
        };
        let Some(dir) = self.config_dir() else { return login.to_owned() };
        let var = self.home_var();
        if powershell {
            let reset = self.overrides().iter().map(|key| format!("$env:{key}=$null;")).collect::<String>();
            format!("powershell.exe -NoProfile -Command '$ErrorActionPreference=''Stop'';{reset}$env:{var}=Join-Path $HOME ''{dir}''; New-Item -ItemType Directory -Force -Path $env:{var} | Out-Null; Set-Location -LiteralPath $HOME; {login}'")
        } else {
            let unset = self.overrides().join(" ");
            format!("(umask 077 && cd \"$HOME\" && unset {unset} && export {var}=\"$HOME/{dir}\" && mkdir -p \"$HOME/{dir}\" && {login})")
        }
    }
}

pub fn verified_scope(user: &str, workspace: &str, plan: &str) -> Option<String> {
    [user, workspace, plan].iter().all(|s| !s.is_empty() && s.len() <= 128 && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))).then(|| format!("verified:{user}:{workspace}:{plan}"))
}

impl QuotaEntry {
    pub fn equivalent(&self, other: &Self) -> bool {
        self.scope.provider == other.scope.provider
            && self.account.as_deref().is_some_and(|s| s.starts_with("verified:"))
            && self.account == other.account
            && self.plan == other.plan
            && self.availability != QuotaAvailability::SignedOut
            && other.availability != QuotaAvailability::SignedOut
            && self.buckets.len() == other.buckets.len()
            && !self.buckets.is_empty()
            && self.buckets.iter().all(|m| other.buckets.iter().any(|n| same_window(&m.bucket, &n.bucket)))
    }
}
