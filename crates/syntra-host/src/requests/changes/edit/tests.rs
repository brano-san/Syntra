#![allow(clippy::unwrap_used)]
use super::*;

fn edit(patches: &[&str]) -> AgentEdit {
    AgentEdit { worktree: String::new(), head: String::new(), dirty: Vec::new(), path: "sample.txt".into(), other_paths: vec![], patches: patches.iter().copied().map(Arc::from).collect() }
}

#[test]
fn edit_replays_codex_and_claude_without_guessing_context_or_offsets() {
    let codex = "@@ -1,2 +1,2 @@\n alpha\n-beta\n+gamma\n";
    let claude = format!("--- a/sample.txt\n+++ b/sample.txt\n{codex}");
    for patch in [codex, &claude] {
        assert_eq!(patch::replay("alpha\nbeta\n", &edit(&[patch])).unwrap(), ("alpha\ngamma\n".into(), codex.lines().map(String::from).collect()));
        assert_eq!(patch::replay("alpha\r\nbeta\r\n", &edit(&[patch])).unwrap().0, "alpha\r\ngamma\r\n");
        for bad in ["beta\n", "alpha\nbeta", "alpha\nbeta\0\n", "alpha\r\nbeta\n", "alpha\nmanual\n"] {
            assert!(patch::replay(bad, &edit(&[patch])).is_none());
        }
    }
    let multi = "@@ -1 +1,2 @@\n-alpha\n+A\n+B\n@@ -3 +4 @@\n-x\n+y\n";
    assert_eq!(patch::replay("alpha\nbeta\nx\n", &edit(&[codex, multi])).unwrap().0, "A\nB\ngamma\ny\n");
    let insert = "@@ -1,0 +2 @@\n+more\n";
    assert_eq!(patch::replay("a\nb\n", &edit(&[insert])).unwrap().0, "a\nmore\nb\n");
}

#[test]
fn edit_incomplete_ambiguous_or_excessive_patches_are_unavailable() {
    for patch in [
        "",
        "a",
        "--- a/wrong\n+++ b/wrong\n@@ -1 +1 @@\n-a\n+b\n",
        "@@ -1 +1 @@\n-a\n",
        "@@ -1 +2 @@\n-a\n+b\n",
        "@@ -0 +0 @@\n-a\n+b\n",
        "@@ -1 +1 @@\n-a\n+b\n+c\n",
        "@@ -1 +1 @@\n-a\n+b\n@@ -1 +1 @@\n-a\n+c\n",
        "@@ -1 +1 @@\n-a\n+b\n\\ No newline at end of file\n",
        "@@ -1 +1 @@\n-a\n+b\u{202e}\n",
        "@@ -1 +1 @@\n-a\n+b\n… truncated …",
    ] {
        assert!(patch::replay("a\n", &edit(&[patch])).is_none(), "{patch:?}");
    }
    assert!(patch::replay("a\n", &edit(&[&"a".repeat(65537)])).is_none());
    for name in [".git", ".Git ", ".env", ".ssh", "credentials.json", "f:stream", "..", "aux.txt", "a\\b", "s\u{202e}r"] {
        assert!(!safe_component(name), "{name}");
    }
}

#[cfg(unix)]
#[test]
fn edit_linux_pins_directory_and_file_and_refuses_competing_writers() {
    use std::os::unix::fs::symlink;
    let dir = std::env::temp_dir().join(format!("syntra-guard-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("sample.txt");
    fs::write(&path, "edited").unwrap();
    let competing = OpenOptions::new().write(true).open(&path).unwrap();
    assert!(guard::Guard::acquire(path.clone(), true).is_none());
    drop(competing);
    let mut guard = guard::Guard::acquire(path.clone(), true).unwrap();
    assert!(guard.verify(b"edited").is_some());
    assert_eq!(guard.reject(b"original", b"edited"), EditResult::Decided(EditDecision::Reject));
    drop(guard);
    let mut guard = guard::Guard::acquire(path.clone(), true).unwrap();
    fs::rename(&path, dir.join("old")).unwrap();
    fs::write(&path, "manual").unwrap();
    assert!(guard.verify(b"original").is_none());
    drop(guard);
    let alias = dir.join("alias");
    symlink(&path, &alias).unwrap();
    assert!(guard::Guard::acquire(alias.clone(), true).is_none());
    fs::remove_file(alias).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "manual");
    fs::remove_file(&path).unwrap();
    fs::remove_file(dir.join("old")).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[test]
fn edits_and_images_protect_the_same_names() {
    let root = std::env::temp_dir();
    assert!(relative(&root, &root, "src/settings.json").is_some());
    for name in PROTECTED_NAMES {
        for name in [name.to_owned(), name.to_ascii_uppercase(), format!("nested/{name}")] {
            assert!(relative(&root, &root, &name).is_none(), "{name}");
            assert!(relative(&root, &root, &format!("{name}/settings.json")).is_none(), "{name}");
        }
    }
    assert!([".codex", ".claude", ".zcode", ".gemini"].iter().all(|folder| PROTECTED_NAMES.contains(folder)));
}
