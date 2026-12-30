use super::*;

impl Probe {
    fn read(&self, root: &Path, query: GitQuery) -> GitData {
        let request = Request::ReadGit { cwd: root.to_str().unwrap().into(), query };
        let Reply::GitData(data) = reply(&self.rx, self.host.request(request)).unwrap() else { panic!() };
        data
    }

    fn files(&self, root: &Path) -> GitStats {
        let GitData::Files(stats) = self.read(root, GitQuery::Files { include_untracked: true }) else { panic!() };
        *stats
    }

    fn diff(&self, stats: &GitStats, path: &str) -> GitData {
        self.read(Path::new(&stats.worktree), GitQuery::Diff { worktree: stats.worktree.clone(), path: path.into() })
    }
}

fn repo(name: &str, paths: &[&str]) -> Temp {
    let temp = Temp::new(name);
    git(&temp.0, &["init", "-b", "main"]);
    git(&temp.0, &["config", "core.autocrlf", "false"]);
    for path in paths {
        fs::write(temp.0.join(path), format!("first\n\n{path}\n")).unwrap();
    }
    git(&temp.0, &["add", "."]);
    git(&temp.0, &["commit", "-m", "base"]);
    temp
}

#[test]
fn submodule_pointer_counts_and_diff_exclude_dirty_contents() {
    let temp = repo("gitlinks", &["file"]);
    let root = &temp.0;
    let sub = root.join("sub");
    git(root, &["init", "-b", "main", "sub"]);
    git(&sub, &["commit", "--allow-empty", "-m", "sub-base"]);
    git(root, &["add", "sub"]);
    git(root, &["commit", "-m", "gitlink"]);
    fs::write(sub.join("untracked"), "new").unwrap();
    let probe = Probe::new();
    assert_eq!(probe.files(root).changed, 0);
    git(&sub, &["commit", "--allow-empty", "-m", "sub-next"]);
    for staged in [false, true] {
        if staged {
            git(root, &["add", "sub"]);
        }
        let stats = probe.files(root);
        assert_eq!((stats.changed, stats.additions, stats.deletions), (1, 1, 1));
        assert_eq!(stats.files[0].path, "sub");
        let GitData::Diff(diff) = probe.diff(&stats, "sub") else { panic!() };
        assert_eq!(diff.lines.len(), 2);
        assert!(diff.lines.iter().all(|l| l.text.starts_with("Subproject commit ")));
    }
    git(root, &["commit", "-m", "pointer"]);
    git(root, &["mv", "sub", "renamed"]);
    let stats = probe.files(root);
    assert_eq!(stats.files[0].path, "renamed");
    assert_eq!(probe.diff(&stats, "renamed"), GitData::Notice(DiffNotice::Renamed));
}

#[test]
fn clean_filters_are_never_run_or_counted() {
    let temp = repo("git-clean", &["filtered.txt", "counted"]);
    let root = &temp.0;
    fs::write(root.join(".gitattributes"), "*.txt filter=trap\n").unwrap();
    git(root, &["add", ".gitattributes"]);
    git(root, &["commit", "-m", "attributes"]);
    git(root, &["config", "filter.trap.clean", "echo ran > trap-output; cat"]);
    fs::write(root.join("filtered.txt"), "not the stored representation\n").unwrap();
    fs::write(root.join("counted"), "first\n\ncounted\nextra\n").unwrap();
    let probe = Probe::new();
    let stats = probe.files(root);
    assert_eq!((stats.additions, stats.deletions), (1, 0));
    assert_eq!(stats.coverage, GitCoverage::IncompleteCounts);
    let file = stats.files.iter().find(|f| f.path == "filtered.txt").unwrap();
    assert_eq!((file.kind, file.additions, file.deletions), (GitFileKind::Filtered, 0, 0));
    assert_eq!(probe.diff(&stats, "filtered.txt"), GitData::Notice(DiffNotice::Filtered));
    assert!(!root.join("trap-output").exists());
}

#[test]
fn exhausted_line_budget_keeps_small_untracked_files_openable() {
    let temp = repo("git-budget-small", &["tracked"]);
    let root = &temp.0;
    fs::write(root.join("a"), vec![b'x'; 32 << 20]).unwrap();
    fs::write(root.join("b"), "one line\n").unwrap();
    let probe = Probe::new();
    let stats = probe.files(root);
    assert_eq!(stats.coverage, GitCoverage::IncompleteCounts);
    let file = stats.files.iter().find(|f| f.path == "b").unwrap();
    let GitData::Diff(diff) = probe.read(root, GitQuery::Untracked { worktree: stats.worktree, path: file.path.clone() }) else { panic!() };
    assert_eq!(diff.lines[0].text, "one line");
    assert_eq!(file.kind, GitFileKind::Uncounted);
}

#[test]
fn unreadable_counts_do_not_invalidate_the_file_list() {
    let temp = repo("git-budget", &["tracked"]);
    let root = &temp.0;
    fs::File::create(root.join("big")).unwrap().set_len((32 << 20) + 1).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("missing", root.join("link")).unwrap();
    let stats = Probe::new().files(root);
    assert_eq!(stats.coverage, GitCoverage::IncompleteCounts);
    assert_eq!(stats.changed as usize, stats.files.len());
    assert_eq!(stats.files[0].kind, GitFileKind::Unreadable);
    #[cfg(unix)]
    assert_eq!((stats.files[1].kind, stats.additions), (GitFileKind::Link, 1));
}

#[test]
fn cached_removal_and_untracked_copy_have_independent_counts_and_diffs() {
    let temp = repo("git-cached", &["copy"]);
    let root = &temp.0;
    git(root, &["rm", "--cached", "copy"]);
    fs::write(root.join("copy"), "replacement\n").unwrap();
    let probe = Probe::new();
    let stats = probe.files(root);
    let rows = stats.files.iter().map(|f| (f.status.as_str(), f.additions, f.deletions)).collect::<Vec<_>>();
    assert_eq!(rows, [("D ", 0, 3), ("??", 1, 0)]);
    let GitData::Diff(old) = probe.diff(&stats, "copy") else { panic!() };
    assert_eq!(old.lines.len(), 3);
    assert!(old.lines.iter().all(|line| line.after.is_none()));
    let GitData::Diff(new) = probe.read(root, GitQuery::Untracked { worktree: stats.worktree, path: "copy".into() }) else { panic!() };
    assert_eq!(new.lines.len(), 1);
    assert_eq!(new.lines[0].text, "replacement");
}

#[test]
fn diff_reports_metadata_and_unsupported_text_without_stale_selection_errors() {
    let temp = repo("git-notices", &["before", "mode", "blank", "encoding", "control", "type"]);
    let root = &temp.0;
    git(root, &["config", "diff.suppressBlankEmpty", "true"]);
    git(root, &["config", "core.filemode", "false"]);
    git(root, &["mv", "before", "after"]);
    git(root, &["update-index", "--chmod=+x", "mode"]);
    fs::write(root.join("blank"), "first\n\nnew\n").unwrap();
    fs::write(root.join("encoding"), b"\xff\n").unwrap();
    fs::write(root.join("control"), b"\x0c\n").unwrap();
    fs::write(root.join("empty"), "").unwrap();
    fs::remove_file(root.join("type")).unwrap();
    git(root, &["init", "-b", "main", "type"]);
    git(&root.join("type"), &["commit", "--allow-empty", "-m", "type"]);
    git(root, &["add", "type"]);
    let probe = Probe::new();
    let stats = probe.files(root);
    for (path, notice) in [("after", DiffNotice::Renamed), ("mode", DiffNotice::Permissions), ("empty", DiffNotice::Empty), ("encoding", DiffNotice::Encoding), ("control", DiffNotice::Controls), ("type", DiffNotice::TypeChanged)] {
        assert_eq!(probe.diff(&stats, path), GitData::Notice(notice), "{path}");
    }
    let GitData::Diff(lines) = probe.diff(&stats, "blank") else { panic!() };
    assert!(lines.lines.iter().any(|line| line.text.is_empty() && line.before == Some(2) && line.after == Some(2)));
}

#[test]
fn turn_start_reads_head_without_listing_untracked_files() {
    let temp = repo("git-head-only", &["tracked"]);
    let root = &temp.0;
    let probe = Probe::new();
    let before = probe.files(root);
    for i in 0..129 {
        fs::write(root.join(format!("untracked-{i}")), "new\n").unwrap();
    }
    let GitData::Files(stats) = probe.read(root, GitQuery::TurnStart) else { panic!() };
    assert_eq!(stats.baseline, before.baseline);
    assert_eq!(stats.worktree, before.worktree);
    assert!(stats.files.is_empty());
    assert_eq!(stats.coverage, GitCoverage::IncompleteList);
}

#[test]
fn read_only_diff_from_second_turn_excludes_the_first_commit() {
    let temp = repo("git-turns", &["first", "second", "third"]);
    let root = &temp.0;
    let probe = Probe::new();
    let mut starts = Vec::new();
    for path in ["first", "second", "third"] {
        let GitData::Files(stats) = probe.read(root, GitQuery::TurnStart) else { panic!() };
        assert_eq!(stats.changed, 0);
        assert_eq!(stats.baseline, probe.files(root).baseline);
        fs::write(root.join(path), "replacement\n").unwrap();
        let GitData::Files(dirty) = probe.read(root, GitQuery::TurnStart) else { panic!() };
        assert_eq!(dirty, stats);
        starts.push(stats);
        git(root, &["commit", "-am", path]);
    }
    fs::write(root.join("third"), "manual edit\n").unwrap();
    let index = fs::read(root.join(".git/index")).unwrap();
    let base = &starts[1];
    let query = |path| GitQuery::Since { worktree: base.worktree.clone(), head: base.baseline.clone().unwrap(), path };
    let GitData::Files(stats) = probe.read(root, query(None)) else { panic!() };
    assert_eq!(stats.files.iter().map(|file| file.path.as_str()).collect::<Vec<_>>(), ["second", "third"]);
    let GitData::Diff(diff) = probe.read(root, query(Some("third".into()))) else { panic!() };
    assert_eq!(diff.head, base.baseline.as_deref().unwrap());
    assert!(diff.lines.iter().any(|line| line.text == "manual edit"));
    assert_eq!(fs::read(root.join(".git/index")).unwrap(), index);
    assert_eq!(fs::read_to_string(root.join("third")).unwrap(), "manual edit\n");
}
