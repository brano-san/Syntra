#![allow(clippy::unwrap_used)]
use super::*;
use super::discovery::{places, program, Scope};
use super::search::{prepare_with, SearchPaths};
use std::fs;

#[test]
fn qwen_cmd_requires_official_package_and_rejects_native_fallback() {
    let root = env::temp_dir().join(format!("syntra-qwen-shim-{}", std::process::id()));
    let project = root.join("repo");
    let bin = root.join("tools");
    let package = bin.join("node_modules/@qwen-code/qwen-code");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&project).unwrap();
    fs::create_dir_all(&package).unwrap();
    let file = bin.join("qwen.cmd");
    let script = package.join("cli-entry.js");
    let meta = package.join("package.json");
    fs::write(&file, "node_modules/@qwen-code/qwen-code/cli-entry.js node_modules/other.exe").unwrap();
    fs::write(&script, []).unwrap();
    fs::write(bin.join("node_modules/other.exe"), program(3)).unwrap();
    fs::write(bin.join("node.exe"), program(3)).unwrap();
    let mut search = discovery::Search::new("qwen", &project, "", false, &places(&root)).unwrap();
    let mut args = Vec::new();
    assert!(search.candidate(&file, false, &mut args).is_err());
    fs::write(&meta, br#"{"name":"other","bin":{"qwen":"cli-entry.js"}}"#).unwrap();
    assert!(search.candidate(&file, false, &mut args).is_err());
    fs::write(&meta, br#"{"name":"@qwen-code/qwen-code","bin":{"qwen":"cli-entry.js"}}"#).unwrap();
    assert_eq!(Path::new(&search.candidate(&file, false, &mut args).unwrap()), bin.join("node.exe"));
    assert_eq!(args.len(), 1);
    assert_eq!(Path::new(&args[0]), script);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn review_provider_in_subfolder_rejects_ancestor_node_modules() {
    let repo = env::temp_dir().join(format!("syntra-ancestor-{}", std::process::id()));
    let project = repo.join("packages/app");
    let modules = repo.join("node_modules/.bin");
    let nested = repo.join("packages/node_modules/.bin");
    for dir in [&project, &modules, &nested, &repo.join(".git")] {
        fs::create_dir_all(dir).unwrap();
    }
    let cwd = project.canonicalize().unwrap();
    let scope = Scope::new(cwd, &repo, repo.canonicalize().unwrap());
    let trusted = [&modules, &nested].map(|dir| scope.allows(dir));
    fs::remove_dir_all(repo).unwrap();
    assert_eq!(trusted, [false, false]);
}

#[test]
fn refreshed_registry_path_preserves_process_precedence_and_filters_projects() {
    let root = env::temp_dir().join(format!("syntra-path-{}", std::process::id()));
    let project = root.join("repo");
    let modules = project.join("node_modules/.bin");
    let first = root.join("tools");
    let installed = root.join("new");
    for dir in [&modules, &first, &installed] {
        fs::create_dir_all(dir).unwrap();
    }
    for dir in [&project, &modules] {
        fs::write(dir.join("codex.exe"), []).unwrap();
    }
    let mut launch = Launch { program: Program::Named("codex.exe".into()), cwd: project.to_str().unwrap().into(), args: vec![], env: vec![] };
    let process = first.to_str().unwrap().to_string();
    let system = env::join_paths([&project, &modules, &first]).unwrap().into_string().unwrap();
    let path = |user: Option<String>| [Some(process.clone()), Some(system.clone()), user].into_iter().flatten().collect::<Vec<_>>().join(";");
    let cache = SearchPaths::default();
    let places = places(&root);
    assert_eq!(prepare_with(&mut launch.clone(), &cache, false, || Some(path(None)), &places).unwrap_err().kind, HostErrorKind::NotFound);
    fs::write(installed.join("codex.exe"), program(3)).unwrap();
    let refresh = || Some(path(Some(installed.to_str().unwrap().into())));
    let mut updated = launch.clone();
    assert_eq!(Path::new(&prepare_with(&mut updated, &cache, false, refresh, &places).unwrap()), installed.join("codex.exe"));
    let child_path = updated.env[0].1.as_ref().unwrap();
    assert_eq!(env::split_paths(child_path).collect::<Vec<_>>(), [first.clone(), installed.clone()]);
    fs::write(first.join("codex.exe"), program(3)).unwrap();
    assert_eq!(Path::new(&prepare_with(&mut launch.clone(), &cache, true, refresh, &places).unwrap()), installed.join("codex.exe"));
    assert_eq!(Path::new(&prepare_with(&mut launch, &SearchPaths::default(), true, refresh, &places).unwrap()), first.join("codex.exe"));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn native_claude_is_a_fallback_only_for_default_search() {
    let home = env::temp_dir().join(format!("syntra-native-{}", std::process::id()));
    let bin = home.join(".local/bin");
    fs::create_dir_all(&bin).unwrap();
    let exe = bin.join("claude.exe");
    fs::write(&exe, program(3)).unwrap();
    let mut launch = Launch { program: Program::Named("claude".into()), cwd: home.to_str().unwrap().into(), args: vec![], env: vec![] };
    let cache = SearchPaths::default();
    let prepare = |launch: &mut Launch| prepare_with(launch, &cache, false, || Some(String::new()), &places(&home));
    assert_eq!(Path::new(&prepare(&mut launch.clone()).unwrap()), exe);
    launch.env.push(("Path".into(), Some(String::new())));
    assert_eq!(prepare(&mut launch).unwrap_err().kind, HostErrorKind::NotFound);
    fs::remove_dir_all(home).unwrap();
}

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
    assert_eq!(winget("codex", &root, &root).unwrap(), resolved);
    let result = std::process::Command::new(&resolved).args(["--list", "feedback_16"]).output().unwrap();
    assert!(result.status.success() && String::from_utf8_lossy(&result.stdout).contains("feedback_16"));
    assert!(winget("codex", &root, &dir).is_none());
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn kimi_winget_package_and_npm_script_are_found_without_running_the_command_file() {
    let root = env::temp_dir().join(format!("syntra-kimi-sources-{}", std::process::id()));
    let folder = root.join("Microsoft/WinGet/Packages/MoonshotAI.KimiCodeCLI_Microsoft.Winget.Source_8wekyb3d8bbwe");
    let package = root.join("npm/node_modules/@moonshot-ai/kimi-code");
    let script = package.join("dist/main.mjs");
    for dir in [&folder, script.parent().unwrap()] {
        fs::create_dir_all(dir).unwrap();
    }
    assert!(winget("kimi", &root, &root).is_none());
    let exe = folder.join("kimi.exe");
    fs::write(&exe, program(3)).unwrap();
    assert_eq!(winget("kimi", &root, &root).unwrap(), exe.canonicalize().unwrap());
    assert!(winget_owns("kimi", &exe) && !winget_owns("codex", &exe));
    fs::write(&script, []).unwrap();
    fs::write(root.join("npm/node.exe"), program(3)).unwrap();
    fs::write(package.join("package.json"), br#"{"name":"@moonshot-ai/kimi-code","bin":{"kimi":"dist/main.mjs"}}"#).unwrap();
    let shim = root.join("npm/kimi.cmd");
    fs::write(&shim, r#""%dp0%\node_modules\@moonshot-ai\kimi-code\dist\main.mjs" %*"#).unwrap();
    let mut launch = Launch { program: Program::Named("kimi".into()), cwd: root.to_str().unwrap().into(), args: vec!["login".into()], env: vec![("SYNTRA_KIMI_PATH".into(), Some(shim.to_str().unwrap().into()))] };
    let node = prepare_with(&mut launch, &SearchPaths::default(), true, || Some(root.join("npm").to_str().unwrap().into()), &places(&root)).unwrap();
    assert_eq!(Path::new(&node), root.join("npm/node.exe"));
    assert_eq!(Path::new(launcher(&launch, &node)), script);
    assert!(launch.kimi_login());
    fs::remove_dir_all(root).unwrap();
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
        let stale = prepare_with(&mut Launch { program: Program::Named(name.into()), args: vec![], env: vec![], cwd: facts().home }, &SearchPaths::default(), true, || Some(String::new()), &discovery::Places::current()).unwrap();
        assert_eq!(candidate, PathBuf::from(stale));
    }
    let mut launch = Launch { program: Program::Named("codex".into()), args: vec!["app-server".into()], env: vec![("SYNTRA_CODEX_PATH".into(), Some(codex.to_string_lossy().into()))], cwd: facts().home };
    assert_eq!(Path::new(&prepare(&mut launch).unwrap()), codex);
}
