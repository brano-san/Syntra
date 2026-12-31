#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap().to_path_buf()
}

fn read(path: &str) -> String {
    let path = root().join(path);
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn quoted(text: &str, key: &str) -> Vec<String> {
    let line = text.lines().find(|line| line.split('=').next().is_some_and(|name| name.trim() == key)).unwrap_or_else(|| panic!("{key} is missing"));
    line.split('"').skip(1).step_by(2).map(str::to_owned).collect()
}

fn inputs(workflow: &str, key: &str) -> Vec<String> {
    let prefix = format!("{key}:");
    workflow.lines().filter_map(|line| line.trim().strip_prefix(&prefix)).map(|value| value.trim().to_owned()).collect()
}

fn markdown(directory: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(directory).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if entry.file_type().unwrap().is_dir() {
            if !matches!(entry.file_name().to_str(), Some("target" | "node_modules" | ".git")) {
                markdown(&path, found);
            }
        } else if path.extension().is_some_and(|extension| extension == "md") {
            found.push(path);
        }
    }
}

fn test_targets() -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for group in ["crates", "tools"] {
        for package in fs::read_dir(root().join(group)).unwrap() {
            let Ok(tests) = fs::read_dir(package.unwrap().path().join("tests")) else { continue };
            for test in tests {
                let path = test.unwrap().path();
                if path.extension().is_some_and(|extension| extension == "rs") || path.join("main.rs").is_file() {
                    names.insert(path.file_stem().unwrap().to_str().unwrap().to_owned());
                }
            }
        }
    }
    names
}

fn mentioned_tests(text: &str) -> Vec<String> {
    let words = text.split_whitespace().collect::<Vec<_>>();
    let name = |word: &str| word.trim_start_matches('`').chars().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-')).collect::<String>();
    words.windows(2).filter(|pair| pair[0].trim_start_matches('`') == "--test").map(|pair| name(pair[1])).filter(|name| !name.is_empty()).collect()
}

#[test]
fn every_build_uses_the_pinned_rust() {
    let pin = read("rust-toolchain.toml");
    let channel = quoted(&pin, "channel").remove(0);
    let [major, minor, patch] = channel.split('.').collect::<Vec<_>>()[..] else { panic!("{channel} must name an exact release") };
    assert!([major, minor, patch].iter().all(|part| part.parse::<u32>().is_ok()), "{channel} must name an exact release");
    let supported = format!("{major}.{minor}");
    assert_eq!(quoted(&read("Cargo.toml"), "rust-version"), std::slice::from_ref(&supported));
    assert_eq!(quoted(&read("clippy.toml"), "msrv"), [supported]);

    let workflow = read(".github/workflows/ci.yml");
    let installs = workflow.matches("uses: dtolnay/rust-toolchain@").count();
    assert!(installs > 0);
    assert_eq!(inputs(&workflow, "toolchain"), vec![channel.clone(); installs]);
    assert_eq!(inputs(&workflow, "components"), vec![quoted(&pin, "components").join(", "); installs]);
    assert_eq!(inputs(&workflow, "targets"), vec![quoted(&pin, "targets").join(", "); installs]);
    for page in ["README.md", "README.ru.md"] {
        assert!(read(page).contains(&channel), "{page} must name Rust {channel}");
    }
}

#[test]
fn documents_match_the_host_protocol_and_the_workflow() {
    let client = read("crates/syntra-host/src/client/session.rs");
    let images = client.split("Profile images require host protocol ").nth(1).unwrap().split('"').next().unwrap();
    assert!(read("docs/architecture/images.md").contains(&format!("протокол {images} предоставляет `ReadProfileImage`")));
    let npm = client.lines().find(|line| line.contains("request.requires_npm_protection()")).unwrap();
    let npm = npm.split("Ordering::Acquire) < ").nth(1).unwrap().split(' ').next().unwrap();
    assert!(read("docs/architecture/provider-maintenance.md").contains(&format!("Обновление через npm с предварительной загрузкой требует версии {npm} ")));
    let release = read("docs/RELEASE.md");
    let pin = release.lines().find(|line| line.contains("`toolchain`") && line.contains("ci.yml")).unwrap();
    assert!(pin.contains("во всех установках Rust"), "{pin}");
}

#[test]
fn a_failed_test_does_not_hide_the_others_and_the_cache_key_ignores_versions() {
    let workflow = read(".github/workflows/ci.yml");
    let runs = workflow.lines().filter(|line| line.contains("cargo test")).collect::<Vec<_>>();
    assert!(!runs.is_empty());
    for run in runs {
        assert!(run.contains("--no-fail-fast"), "{run}");
    }
    assert!(!workflow.contains("hashFiles("), "rust-cache already hashes the manifests without workspace versions");
}

#[test]
fn documents_name_only_existing_tests() {
    assert_eq!(mentioned_tests("Run `--test first` and `cargo test --test second -- --test-threads=2`"), ["first", "second"]);
    let known = test_targets();
    let mut pages = vec![];
    markdown(&root().join("docs"), &mut pages);
    markdown(&root().join("tools"), &mut pages);
    pages.extend(["AGENTS.md", "README.md", "README.ru.md"].map(|page| root().join(page)));
    let mut mentioned = 0;
    let mut missing = vec![];
    for page in pages {
        for name in mentioned_tests(&fs::read_to_string(&page).unwrap()) {
            mentioned += 1;
            if !known.contains(&name) {
                missing.push(format!("{}: {name}", page.display()));
            }
        }
    }
    assert!(mentioned > 0);
    assert!(missing.is_empty(), "missing tests: {missing:#?}");
}
