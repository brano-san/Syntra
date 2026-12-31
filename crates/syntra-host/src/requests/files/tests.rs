#![allow(clippy::unwrap_used, clippy::panic)]
use super::*;

#[test]
fn unreadable_ignore_lines_preserve_other_rules_and_file_suggestions() {
    let root = std::env::temp_dir().join(format!("syntra-ignore-{}", std::process::id()));
    let nested = root.join("nested");
    fs::create_dir_all(&nested).unwrap();
    fs::write(root.join(".gitignore"), b"# \xff\nhidden\n").unwrap();
    fs::write(root.join("hidden"), "").unwrap();
    fs::write(nested.join("visible"), "").unwrap();
    let cache = Cache::default();
    let search = |partial| {
        let reply = cache.search(root.to_str().unwrap().into(), String::new(), true, &AtomicBool::new(false)).unwrap();
        let Reply::FileSuggestions { paths, truncated } = reply else { panic!("{reply:?}") };
        assert_eq!(truncated, partial);
        assert!(paths.iter().any(|p| p == "nested/visible"));
        assert!(!paths.iter().any(|p| p == "hidden"));
        paths
    };
    search(false);
    fs::write(root.join(".gitignore"), "hidden\n").unwrap();
    let rules = nested.join(".gitignore");
    fs::write(&rules, b"\xff\xfe*\0.\0x\0\n\0").unwrap();
    search(true);
    fs::write(nested.join("skip"), "").unwrap();
    fs::write(&rules, b"skip\r\ninvalid-\xfe\n").unwrap();
    assert!(!search(true).iter().any(|p| p == "nested/skip"));
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        fs::write(&rules, "skip\n").unwrap();
        let _lock = OpenOptions::new().read(true).share_mode(0).open(&rules).unwrap();
        assert!(search(true).iter().any(|p| p == "nested/skip"));
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn nested_ignore_fuzzy_refresh_and_limits() {
    let dir = std::env::temp_dir().join(format!("syntra-index-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
    fs::create_dir_all(&dir).unwrap();
    for path in [
        "src/Мой проект.rs",
        "src/book/a1.rs",
        "src/a2.rs",
        "src/a3.rs",
        "src/keep.tmp",
        "src/deep/drop.tmp",
        "src/ignore.txt",
        "src/deep/ignore.txt",
        "target/f.rs",
        "node_modules/f.rs",
        ".git/config",
        "lib/target/file",
        "tmp folder/build.txt",
        "test#name",
        "!input",
        "z/foo.rs",
    ] {
        let path = dir.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    }
    fs::write(dir.join(".gitignore"), "*.tmp\n/src/**/a[1-2].rs\ntmp folder/\n\\!input\n# comment\n").unwrap();
    fs::write(dir.join("src/.gitignore"), "!keep.tmp\n/ignore.t?t\n").unwrap();
    let cache = Cache::default();
    let stop = AtomicBool::new(false);
    let search = |q: &str, refresh| cache.search(dir.to_str().unwrap().into(), q.into(), refresh, &stop);
    let paths = |query: &str, refresh| {
        let Reply::FileSuggestions { paths, truncated: false } = search(query, refresh).unwrap() else { panic!() };
        paths
    };
    assert_eq!(paths("", true), [".gitignore", "src/.gitignore", "src/a3.rs", "src/deep/ignore.txt", "src/keep.tmp", "src/Мой проект.rs", "test#name", "z/foo.rs"]);
    assert_eq!(paths("МПР", false), ["src/Мой проект.rs"]);
    assert_eq!(paths("src/", false).len(), 5);
    fs::write(dir.join("new"), "").unwrap();
    assert!(paths("new", false).is_empty());
    assert_eq!(paths("new", true), ["new"]);
    for i in 0..MAX_RESULTS {
        fs::write(dir.join(format!("{i}")), "").unwrap();
    }
    assert!(matches!(search("",true),Ok(Reply::FileSuggestions{paths,truncated:true}) if paths.len()==MAX_RESULTS));
    stop.store(true, Ordering::Release);
    assert_eq!(search("", false).unwrap_err().kind, HostErrorKind::Cancelled);
    fs::remove_dir_all(&dir).unwrap();
    stop.store(false, Ordering::Release);
    assert!(search("", true).is_err());
    assert!(search("", false).is_err());
    assert!(cache.search(r"\\wsl$\test".to_owned(), String::new(), true, &stop).is_err());
}

#[test]
fn mention_queries_filter_only_the_index_and_never_change_root() {
    let dir = std::env::temp_dir().join(format!("syntra-mentions-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
    let root = dir.join("project");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src").join("local.rs"), "").unwrap();
    fs::write(dir.join("outside.rs"), "").unwrap();
    let cache = Cache::default();
    let stop = AtomicBool::new(false);
    let search = |q: &str| cache.search(root.to_str().unwrap().into(), q.into(), false, &stop);
    for query in ["../outside.rs", r"..\outside.rs", r"\\server\share", r"\\?\C:\", r"src/..\outside.rs", "src%2flocal.rs", "local.rs:stream", "local\u{202e}.rs", "CON", "NUL", "a\0b"] {
        assert!(matches!(search(query), Ok(Reply::FileSuggestions {paths, ..}) if paths.is_empty()));
    }
    assert!(matches!(search(&"x".repeat(513)), Err(e) if e.kind == HostErrorKind::Unsupported));
    assert!(matches!(search("rs"), Ok(Reply::FileSuggestions {paths, ..}) if paths == ["src/local.rs"]));
    fs::remove_dir_all(dir).unwrap();
}
