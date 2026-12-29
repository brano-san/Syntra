#![allow(clippy::unwrap_used)]
use super::*;
use std::fs;
#[test]
fn feedback_16_winget_shim_resolves_native_only_and_rejects_stale_files() {
    let root = std::env::temp_dir().join(format!("syntra-установка codex-{}", std::process::id()));
    let dir = root.join("Microsoft/WinGet/Packages/OpenAI.Codex_Microsoft.Winget.Source_8wekyb3d8bbwe");
    fs::create_dir_all(&dir).unwrap();
    let shim = dir.join("codex.cmd");
    fs::write(&shim, "@exit /b 92").unwrap();
    assert!(check(&shim, &[], &root, 0).is_err());
    let exe = dir.join(if cfg!(target_arch = "aarch64") { "codex-aarch64-pc-windows-msvc.exe" } else { "codex-x86_64-pc-windows-msvc.exe" });
    fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
    let resolved = check(&shim, &[], &root, 0).unwrap();
    assert_eq!(resolved, exe.canonicalize().unwrap());
    assert_eq!(winget(&root, &root).unwrap(), resolved);
    let result = std::process::Command::new(&resolved).args(["--list", "feedback_16"]).output().unwrap();
    assert!(result.status.success() && String::from_utf8_lossy(&result.stdout).contains("feedback_16"));
    assert!(winget(&root, &dir).is_none());
    fs::remove_dir_all(&root).unwrap();
}

#[test]
#[ignore = "requires installed Claude Desktop, standalone Claude Code and Codex, and the OpenAI.Codex package"]
fn installed_windows_provider_sources() {
    let claude = registry::package("Claude_pzs8sxrjxfjjc").unwrap();
    assert!(!discovery::console(&claude.join("app/Claude.exe")));
    let codex = registry::package("OpenAI.Codex_2p2nqsd0c76g0").unwrap().join("app/resources/codex.exe");
    assert!(discovery::console(&codex));
    for name in ["claude", "codex"] {
        let mut launch = Launch { program: Program::Named(name.into()), args: vec![], env: vec![], cwd: facts().home };
        let candidate = PathBuf::from(prepare(&mut launch).unwrap());
        assert!(candidate.ends_with(format!("{name}.exe")));
        assert!(candidate.components().any(|c| c.as_os_str() == "node_modules"));
        let mut envs = vec![];
        let stale = discovery::resolve(name, Path::new(&facts().home), "", true, &mut envs, &mut vec![]).unwrap();
        assert_eq!(candidate, PathBuf::from(stale));
    }
    let mut launch = Launch { program: Program::Named("codex".into()), args: vec!["app-server".into()], env: vec![("SYNTRA_CODEX_PATH".into(), Some(codex.to_string_lossy().into()))], cwd: facts().home };
    assert_eq!(Path::new(&prepare(&mut launch).unwrap()), codex);
}
