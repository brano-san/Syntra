use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(from = "StoredProvider", into = "StoredProvider")]
pub enum ProviderKind {
    Claude,
    Codex,
    Acp(AcpAgent),
    ZCode,
}

impl ProviderKind {
    pub const ANTIGRAVITY: Self = Self::Acp(AcpAgent::Antigravity);

    pub fn managed_cli(self) -> bool {
        !self.is_acp() || self == Self::ANTIGRAVITY
    }

    pub fn requires_model(self) -> bool {
        matches!(self, Self::ZCode | Self::Acp(AcpAgent::OpenCode))
    }

    pub fn supports_file_references(self) -> bool {
        self.managed_cli() || self == Self::Acp(AcpAgent::OpenCode)
    }

    pub fn is_acp(self) -> bool {
        matches!(self, Self::Acp(_))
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
    Antigravity => ("Antigravity", "agy", ["acp"]),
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
            Self::Grok | Self::Antigravity => format!("{} login", self.program()),
            Self::DeepSeek => format!("{} --help", self.program()),
            _ => self.program().into(),
        }
    }
}
