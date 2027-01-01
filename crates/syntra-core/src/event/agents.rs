use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(from = "StoredProvider", into = "StoredProvider")]
pub enum ProviderKind {
    Claude,
    Codex,
    Acp(AcpAgent),
    ZCode,
    Antigravity,
}

impl ProviderKind {
    #[allow(non_upper_case_globals)]
    pub const Qwen: Self = Self::Acp(AcpAgent::Qwen);
    #[allow(non_upper_case_globals)]
    pub const Kimi: Self = Self::Acp(AcpAgent::Kimi);

    pub fn is_opencode(self) -> bool {
        self == Self::Acp(AcpAgent::OpenCode)
    }

    pub fn uses_cli_policy(self) -> bool {
        matches!(self, Self::Antigravity | Self::Acp(_))
    }

    pub fn managed_cli(self) -> bool {
        matches!(self, Self::Qwen | Self::Kimi) || self.is_opencode() || !matches!(self, Self::Acp(_))
    }

    pub fn program(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::ZCode => "zcode",
            Self::Antigravity => "agy",
            Self::Acp(agent) => agent.program(),
        }
    }

    pub fn supports_profiles(self) -> bool {
        matches!(self, Self::Claude | Self::Codex | Self::ZCode)
    }

    pub fn requires_model(self) -> bool {
        matches!(self, Self::ZCode | Self::Acp(AcpAgent::OpenCode))
    }

    pub fn supports_file_references(self) -> bool {
        self.managed_cli()
    }

    pub fn uses_acp(self) -> bool {
        self.uses_cli_policy() && !self.is_opencode() && !matches!(self, Self::Qwen | Self::Kimi)
    }

    pub fn shares_process(self) -> bool {
        matches!(self, Self::Codex | Self::Kimi) || self.is_opencode()
    }

    pub fn usage_in_history(self) -> bool {
        self == Self::Kimi
    }

    pub fn account_model(self, model: &str) -> bool {
        self == Self::Kimi && model.starts_with("kimi-code/")
    }

    pub fn device_login(self) -> bool {
        self == Self::Kimi
    }

    pub fn loads_project_skills(self) -> bool {
        self == Self::Kimi
    }

    pub fn starts_on_demand(self) -> bool {
        self == Self::Kimi
    }

    pub fn inlines_media(self, media_type: &str) -> bool {
        match self {
            Self::Antigravity | Self::Qwen => true,
            Self::Kimi => media_type.starts_with("image/"),
            _ => false,
        }
    }

    pub fn runs_commands_as_turns(self) -> bool {
        self.uses_acp() || matches!(self, Self::Qwen | Self::Kimi)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum StoredProvider {
    Claude,
    Codex,
    OpenCode,
    Qwen,
    Kimi,
    Vibe,
    Antigravity,
    Devin,
    Grok,
    Mimo,
    MiniMax,
    DeepSeek,
    Muse,
    #[serde(rename = "zcode")]
    ZCode,
}

macro_rules! agents {
    ($($agent:ident => ($label:literal, $program:literal, [$($arg:literal),*])),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum AcpAgent { $($agent),+ }

        impl From<StoredProvider> for ProviderKind {
            fn from(provider: StoredProvider) -> Self {
                match provider {
                    StoredProvider::Claude => Self::Claude,
                    StoredProvider::Codex => Self::Codex,
                    StoredProvider::ZCode => Self::ZCode,
                    StoredProvider::Antigravity => Self::Antigravity,
                    $(StoredProvider::$agent => Self::Acp(AcpAgent::$agent)),+
                }
            }
        }

        impl From<ProviderKind> for StoredProvider {
            fn from(provider: ProviderKind) -> Self {
                match provider {
                    ProviderKind::Claude => Self::Claude,
                    ProviderKind::Codex => Self::Codex,
                    ProviderKind::ZCode => Self::ZCode,
                    ProviderKind::Antigravity => Self::Antigravity,
                    $(ProviderKind::Acp(AcpAgent::$agent) => Self::$agent),+
                }
            }
        }

        impl AcpAgent {
            pub const ALL: &'static [Self] = &[$(Self::$agent),+];

            pub fn label(self) -> &'static str {
                match self { $(Self::$agent => $label),+ }
            }

            pub fn program(self) -> &'static str {
                match self { $(Self::$agent => $program),+ }
            }

            pub fn args(self) -> &'static [&'static str] {
                match self { $(Self::$agent => &[$($arg),*]),+ }
            }
        }
    };
}

agents! {
    OpenCode => ("OpenCode", "opencode", ["acp"]),
    Qwen => ("Qwen Code", "qwen", ["--acp"]),
    Kimi => ("Kimi Code", "kimi", ["acp"]),
    Vibe => ("Mistral Vibe", "vibe-acp", []),
    Devin => ("Devin CLI", "devin", ["acp"]),
    Grok => ("Grok Build", "grok", ["agent", "stdio"]),
    Mimo => ("MiMo Code", "mimo", ["acp"]),
    MiniMax => ("MiniMax Code", "mcode", ["acp"]),
    DeepSeek => ("DeepSeek Harness", "dsh", ["--profile","acp"]),
    Muse => ("Muse Code", "muse", ["acp"]),
}

impl AcpAgent {
    pub fn login_command(self) -> String {
        match self {
            Self::OpenCode | Self::Devin | Self::Mimo => format!("{} auth login", self.program()),
            Self::MiniMax => "mcode login".into(),
            Self::Vibe => "vibe".into(),
            Self::Grok => format!("{} login", self.program()),
            Self::DeepSeek => format!("{} --help", self.program()),
            _ => self.program().into(),
        }
    }
}
