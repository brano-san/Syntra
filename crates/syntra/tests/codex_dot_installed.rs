#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use std::path::PathBuf;

#[test]
#[ignore = "Use an absolute SYNTRA_TEST_CODEX path to check the native TUI with an isolated, signed-out profile"]
fn isolated_codex_opens_its_dot_login_gate_inside_syntra() {
    let codex = PathBuf::from(std::env::var_os("SYNTRA_TEST_CODEX").unwrap());
    assert!(codex.is_absolute());
    let shop = Workshop::new();
    let home = shop.0.join("isolated");
    std::fs::create_dir(&home).unwrap();
    let exe = shop.0.join(".local/bin").join(format!("codex{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(codex, exe).unwrap();
    let config = r#"
model_provider = "offline"
model = "local"
chatgpt_base_url = "http://127.0.0.1:1/"
sandbox_mode = "read-only"
cli_auth_credentials_store = "file"
check_for_update_on_startup = false
[analytics]
enabled = false
[feedback]
enabled = false
[model_providers.offline]
name = "Offline"
base_url = "http://127.0.0.1:1/v1"
wire_api = "responses"
requires_openai_auth = false
"#;
    std::fs::write(home.join("config.toml"), config).unwrap();
    // SAFETY: This test binary has one test and sets the isolated profile before creating any threads.
    unsafe {
        for name in ["CODEX_HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME"] {
            std::env::set_var(name, &home);
        }
        for name in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "OPENAI_BASE_URL"] {
            std::env::set_var(name, "http://127.0.0.1:1/");
        }
        for name in ["OPENAI_API_KEY", "CODEX_API_KEY", "CODEX_ACCESS_TOKEN", "OPENAI_ACCESS_TOKEN"] {
            std::env::remove_var(name);
        }
    }
    let mut s = shop.start(false, 1320, 850, 1.);
    s.shot("dot-sidebar");
    s.click(Role::Button, "Codex Dot");
    s.wait_text("Sign in with ChatGPT to open your Dot");
    s.shot("dot-installed-gate");
    s.click(Role::Button, "Close Dot");
    s.wait("back to chat", |t| has(t, Role::Edit, "Write"));
    s.close();
}
