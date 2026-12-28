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
