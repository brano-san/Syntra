use super::*;
use std::path::Path;
use syntra_core::git::{GitStats, GitFileKind, GitCoverage, DiffNotice};
use syntra_core::git::{GitData, GitQuery};
#[path = "git/edits.rs"]
mod edits;
#[path = "git/copies.rs"]
mod copies;
#[path = "git/changes.rs"]
mod changes;

fn git(root: &Path, args: &[&str]) {
    let output = Command::new("git").current_dir(root).args(["-c", "core.hooksPath=/dev/null", "-c", "user.name=Syntra", "-c", "user.email=test@example.invalid", "-c", "commit.gpgsign=false"]).args(args).output().unwrap();
    assert!(output.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&output.stderr));
}

struct Probe {
    host: HostHandle,
    rx: Receiver<HostEvent>,
}

impl Probe {
    fn new() -> Self {
        let (host, rx) = start(true);
        Self { host, rx }
    }

    fn poll(&self, path: &Path, revision: Option<u64>, include_untracked: bool) -> Reply {
        let paths = vec![(path.to_str().unwrap().to_owned(), revision)];
        let req = self.host.request(Request::GitChanges { paths, include_untracked });
        reply(&self.rx, req).unwrap()
    }

    fn result(&self, root: &Path, known: Option<u64>, untracked: bool) -> (u64, GitStats) {
        let deadline = std::time::Instant::now() + WAIT;
        loop {
            match self.poll(root, known, untracked) {
                Reply::GitChanges { index: 0, revision, stats: Some(stats) } => return (revision, stats),
                Reply::GitIdle if std::time::Instant::now() < deadline => std::thread::sleep(Duration::from_millis(100)),
                other => panic!("missing Git stats: {other:?}"),
            }
        }
    }
}

#[test]
fn worktree_is_an_independent_checkout_and_rejects_reuse() {
    let sandbox = Temp::new("worktree");
    let root = sandbox.0.join("work space");
    fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "--quiet"]);
    git(&root, &["commit", "--allow-empty", "-m", "fixture"]);
    let (host, rx) = start(false);
    let add = |name: &str| reply(&rx, host.request(Request::Utility { cwd: root.to_str().unwrap().into(), operation: syntra_core::command::Utility::Worktree(name.into()) }));
    let Reply::Text { text, .. } = add("test").unwrap() else { panic!() };
    assert!(Path::new(text.as_ref()).join(".git").is_file());
    assert!(add("test").is_err());
    assert!(add("../test").is_err());
}

#[test]
fn recover_an_unregistered_dirty_worktree_without_creating_another_checkout() {
    let sandbox = Temp::new("recover");
    let root = sandbox.0.join("main");
    fs::create_dir(&root).unwrap();
    git(&root, &["init", "-b", "main"]);
    fs::write(root.join("a"), "original\n").unwrap();
    git(&root, &["add", "a"]);
    git(&root, &["commit", "-m", "base"]);
    let (host, rx) = start(true);
    let cwd = root.to_str().unwrap().to_owned();
    let create = host.request(Request::Utility { cwd: cwd.clone(), operation: syntra_core::command::Utility::Worktree("test".into()) });
    drop(reply(&rx, create).unwrap());
    let linked = sandbox.0.join("main-test");
    fs::write(linked.join("a"), "unsaved\n").unwrap();
    fs::write(linked.join("manual"), "untracked\n").unwrap();
    let similar = sandbox.0.join("main-test2");
    fs::create_dir(&similar).unwrap();
    git(&similar, &["init", "-b", "main"]);
    let fetch = |query| reply(&rx, host.request(Request::ReadGit { cwd: cwd.clone(), query }));
    let Reply::GitData(GitData::Worktrees(trees)) = fetch(GitQuery::Worktrees).unwrap() else { panic!() };
    assert_eq!(trees.len(), 2);
    let expected = linked.canonicalize().unwrap();
    let tree = trees.into_iter().find(|tree| Path::new(&tree.path).canonicalize().unwrap() == expected).unwrap();
    assert!(tree.branch.is_none());
    assert_eq!(fetch(GitQuery::VerifyWorktree(tree.clone())).unwrap(), Reply::GitData(GitData::Verified(tree.clone())));
    let mut wrong = tree.clone();
    wrong.path = similar.to_str().unwrap().into();
    assert!(fetch(GitQuery::VerifyWorktree(wrong)).is_err());
    assert_eq!(fs::read_to_string(linked.join("a")).unwrap(), "unsaved\n");
    assert_eq!(fs::read_to_string(linked.join("manual")).unwrap(), "untracked\n");
    assert_eq!(fs::read_dir(&sandbox.0).unwrap().count(), 3);
    git(&linked, &["checkout", "-b", "new-branch"]);
    assert!(fetch(GitQuery::VerifyWorktree(tree)).is_err());
    shutdown(&host, &rx);
}

#[test]
fn line_review_proves_both_sides_and_invalidates_renames_insertions_and_head_changes() {
    let sandbox = Temp::new("line-review");
    let root = &sandbox.0;
    git(root, &["init", "-b", "main"]);
    let original = "first\nsecond\nthird\nfourth\nfifth\nlast\n";
    fs::write(root.join("base.txt"), original).unwrap();
    git(root, &["add", "base.txt"]);
    git(root, &["commit", "-m", "fixture"]);
    let (host, rx) = start(true);
    let cwd = root.to_str().unwrap().to_owned();
    let names = host.request(Request::ReadGit { cwd: cwd.clone(), query: GitQuery::Files { include_untracked: true } });
    let Reply::GitData(GitData::Files(stats)) = reply(&rx, names).unwrap() else { panic!() };
    let preview = |path: &str| {
        let query = GitQuery::Diff { worktree: stats.worktree.clone(), path: path.into() };
        let result = reply(&rx, host.request(Request::ReadGit { cwd: cwd.clone(), query })).ok()?;
        let Reply::GitData(GitData::Diff(snapshot)) = result else { panic!() };
        Some(snapshot)
    };
    let updated = original.replace("second", "updated\nnew");
    fs::write(root.join("base.txt"), &updated).unwrap();
    let before = preview("base.txt").unwrap();
    assert!(matches!(before.head.len(), 40 | 64));
    assert_eq!(preview("base.txt").unwrap(), before);
    assert!(before.lines.iter().any(|l| l.before == Some(2) && l.after.is_none() && l.text == "second"));
    assert!(before.lines.iter().any(|l| l.before.is_none() && l.after == Some(3) && l.text == "new"));
    fs::write(root.join("base.txt"), format!("prefix\n{updated}")).unwrap();
    let inserted = preview("base.txt").unwrap();
    assert_ne!(before.stamp, inserted.stamp);
    assert!(inserted.lines.iter().any(|l| l.after == Some(4) && l.text == "new"));
    git(root, &["mv", "base.txt", "новое имя.txt"]);
    assert!(preview("base.txt").is_none());
    let renamed = preview("новое имя.txt").unwrap();
    assert_eq!(renamed.previous_path.as_deref(), Some("base.txt"));
    assert_eq!(inserted.stamp, renamed.stamp);
    git(root, &["commit", "-m", "rename"]);
    fs::write(root.join("новое имя.txt"), &updated).unwrap();
    let fresh = preview("новое имя.txt").unwrap();
    assert_ne!(fresh.head, renamed.head);
    assert!(fresh.previous_path.is_none());
    fs::remove_file(root.join("новое имя.txt")).unwrap();
    assert!(preview("новое имя.txt").unwrap().lines.iter().all(|l| l.before.is_some() && l.after.is_none()));
    fs::write(root.join("manual"), "first\nsecond").unwrap();
    let untracked = preview("manual").unwrap();
    assert_eq!(untracked.lines.len(), 2);
    assert_eq!(untracked.lines[1].after, Some(2));
    fs::write(root.join("binary"), b"a\0b").unwrap();
    fs::write(root.join("control"), "test\u{1e}text").unwrap();
    let query = GitQuery::Diff { worktree: stats.worktree.clone(), path: "control".into() };
    assert_eq!(reply(&rx, host.request(Request::ReadGit { cwd: cwd.clone(), query })).unwrap(), Reply::GitData(GitData::Notice(DiffNotice::Controls)));
    for path in ["binary", "../manual", ".git/config", "/outside-fixture", ".", ""] {
        assert!(preview(path).is_none());
    }
    shutdown(&host, &rx);
}

#[test]
fn git_counts_follow_worktree_and_do_not_mutate_index() {
    let sandbox = Temp::new("watch");
    let root = &sandbox.0;
    let probe = Probe::new();
    assert!(matches!(probe.poll(root, None, true), Reply::GitChanges { stats: None, .. }));
    git(root, &["init", "-b", "main"]);
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join(".gitignore"), "*.ignore\n").unwrap();
    fs::write(root.join("src/файл 1"), "a\nb\nc\n").unwrap();
    fs::write(root.join("old"), "old\n").unwrap();
    fs::write(root.join("gone"), "d\ne").unwrap();
    git(root, &["add", "."]);
    fs::write(root.join("stuff.ignore"), "private\n").unwrap();
    fs::write(root.join("new"), "a\nb").unwrap();
    fs::write(root.join("binary"), b"a\0b\n").unwrap();
    let (version, stats) = probe.result(root, None, true);
    assert_eq!((stats.additions, stats.deletions, stats.changed, stats.staged, stats.untracked), (9, 0, 6, 4, 2));
    assert_eq!(stats.branch, "main");
    assert_eq!(stats.baseline, None);
    assert_eq!(stats.coverage, GitCoverage::Complete);
    assert!(stats.files.iter().any(|f| f.path == "binary" && f.kind == GitFileKind::Binary));
    assert_eq!(probe.poll(root, Some(version), true), Reply::GitIdle);
    git(root, &["commit", "-m", "baseline"]);
    fs::write(root.join("src/файл 1"), "a\nb\nc\nd\ne\n").unwrap();
    git(root, &["add", "src"]);
    fs::write(root.join("src/файл 1"), "a\nb\nz\n").unwrap();
    git(root, &["mv", "old", "new name"]);
    fs::remove_file(root.join("gone")).unwrap();
    let index = fs::read(root.join(".git/index")).unwrap();
    let (version, stats) = probe.result(&root.join("src"), Some(version), true);
    assert_eq!((stats.additions, stats.deletions, stats.changed, stats.staged, stats.unstaged, stats.untracked), (3, 3, 5, 2, 2, 2), "{stats:?}");
    assert!(stats.files.iter().any(|f| f.path == "new name" && f.additions == 0 && f.deletions == 0));
    assert!(stats.baseline.is_some());
    assert_eq!(fs::read(root.join(".git/index")).unwrap(), index);
    let (version, stats) = probe.result(root, Some(version), false);
    assert_eq!((stats.additions, stats.deletions, stats.untracked), (1, 3, 0));
    fs::write(root.join("src/файл 1"), "a\nb\nz\nnext\n").unwrap();
    let (version, stats) = probe.result(root, Some(version), false);
    assert_eq!((stats.additions, stats.deletions), (2, 3));
    git(root, &["commit", "-am", "changes"]);
    git(root, &["checkout", "-b", "feature"]);
    let (_, stats) = probe.result(root, Some(version), false);
    assert_eq!(stats.branch, "feature");
    assert_eq!((stats.additions, stats.deletions, stats.changed), (0, 0, 0));
    shutdown(&probe.host, &probe.rx);
}

#[test]
fn git_worktrees_nested_repos_and_batch_cache_are_separate() {
    let sandbox = Temp::new("trees");
    let root = sandbox.0.join("main");
    let linked = sandbox.0.join("linked");
    let nested = root.join("nested");
    fs::create_dir(&root).unwrap();
    git(&root, &["init", "-b", "main"]);
    fs::write(root.join("a"), "hello\n").unwrap();
    git(&root, &["add", "a"]);
    git(&root, &["commit", "-m", "base"]);
    git(&root, &["worktree", "add", "-b", "second", linked.to_str().unwrap()]);
    git(&root, &["init", "-b", "third", "nested"]);
    fs::write(nested.join("b"), "one\ntwo\n").unwrap();
    fs::write(linked.join("a"), "hello\nworld\n").unwrap();
    let probe = Probe::new();
    let mut paths: Vec<_> = [&root, &linked, &nested].into_iter().map(|p| (p.to_str().unwrap().to_owned(), None)).collect();
    for (i, (branch, added)) in [("main", 0), ("second", 1), ("third", 2)].into_iter().enumerate() {
        let req = probe.host.request(Request::GitChanges { paths: paths.clone(), include_untracked: true });
        let Reply::GitChanges { index, revision, stats: Some(stats) } = reply(&probe.rx, req).unwrap() else { panic!("no stats") };
        assert_eq!(index as usize, i);
        assert_eq!(stats.branch, branch);
        assert_eq!(stats.additions, added);
        paths[i].1 = Some(revision);
    }
    let req = probe.host.request(Request::GitChanges { paths, include_untracked: true });
    assert_eq!(reply(&probe.rx, req).unwrap(), Reply::GitIdle);
    shutdown(&probe.host, &probe.rx);
}

#[test]
#[ignore = "creates a temporary 10000-file repository and measures host latency"]
fn git_large_worktree_bursts() {
    use std::time::Instant;
    let sandbox = Temp::new("performance");
    let root = &sandbox.0;
    git(root, &["init", "-b", "main"]);
    for i in 0..100 {
        let dir = root.join(i.to_string());
        fs::create_dir(&dir).unwrap();
        for j in 0..100 {
            fs::write(dir.join(j.to_string()), "base\n").unwrap();
        }
    }
    git(root, &["add", "."]);
    git(root, &["commit", "-m", "baseline"]);
    let probe = Probe::new();
    let start = Instant::now();
    let (mut version, stats) = probe.result(root, None, true);
    assert_eq!(stats.changed, 0);
    println!("10000 files initial {:?}", start.elapsed());
    let start = Instant::now();
    for _ in 0..100 {
        assert_eq!(probe.poll(root, Some(version), true), Reply::GitIdle);
    }
    println!("100 cached probes average {:?}", start.elapsed() / 100);
    let mut samples = Vec::new();
    for burst in 0..10 {
        for j in 0..25 {
            fs::write(root.join(format!("{burst}/{j}")), "base\nadditional\n").unwrap();
        }
        std::thread::sleep(Duration::from_millis(750));
        let start = Instant::now();
        let (revision, stats) = probe.result(root, Some(version), true);
        samples.push(start.elapsed());
        version = revision;
        assert_eq!(stats.additions, (burst + 1) * 25);
        assert!(stats.files.len() <= 128);
    }
    samples.sort();
    println!("10 bursts x 25 edits, host work only, p50 {:?} p95 {:?}", samples[4], samples[9]);
    shutdown(&probe.host, &probe.rx);
}

#[cfg(windows)]
#[test]
#[ignore = "requires SYNTRA_WSL and SYNTRA_HELPER for an existing Linux helper"]
fn git_wsl_updates_use_linux_host() {
    use std::io::{BufRead, BufReader};
    use syntra_core::git::{AgentEdit, EditAction, EditDecision, EditResult};
    use syntra_host::wsl;
    use syntra_core::target::WslTarget;
    let distro = std::env::var("SYNTRA_WSL").unwrap();
    let helper = std::env::var("SYNTRA_HELPER").unwrap();
    let found = wsl::list().unwrap().into_iter().find(|d| d.name == distro).unwrap();
    let target = WslTarget { registration: found.registration.into(), user: wsl::default_user(&distro).unwrap().into(), distro: distro.as_str().into() };
    let (tx, rx) = bounded(64);
    let host = wsl::start(&target, &helper, Box::new(move |event| drop(tx.send(event)))).unwrap();
    assert!(matches!(next(&rx), HostEvent::Ready(facts) if facts.os=="linux" && facts.registration.as_deref()==Some(&*target.registration)));
    let probe = Probe { host, rx };
    let setup = r#"import pathlib, subprocess, sys, tempfile
with tempfile.TemporaryDirectory(prefix='syntra-git-') as root:
    subprocess.run(['git', 'init', '-q', '-b', 'linux-only', root], check=True)
    tracked = pathlib.Path(root) / 'tracked.txt'
    tracked.write_text('alpha\nbeta\n')
    subprocess.run(['git', '-C', root, '-c', 'core.autocrlf=false', 'add', 'tracked.txt'], check=True)
    subprocess.run(['git', '-C', root, '-c', 'user.name=Test', '-c', 'user.email=test@example.invalid', '-c', 'commit.gpgsign=false', '-c', 'core.hooksPath=/dev/null', 'commit', '--allow-empty', '-qm', 'fixture'], check=True)
    file = pathlib.Path(root) / 'new file'
    file.write_text('a\nb\n')
    print(root, flush=True)
    if sys.stdin.readline():
        file.write_text('a\nb\nc\n')
        tracked.write_text('alpha\ngamma\n')
        sys.stdin.readline()
        assert tracked.read_text() == 'alpha\nbeta\n'
        assert file.read_text() == 'a\nb\nc\n'"#;
    let mut fixture = Command::new("wsl.exe").args(["-d", &distro, "--exec", "python3", "-c", setup]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let path = BufReader::new(fixture.stdout.take().unwrap()).lines().next().unwrap().unwrap();
    let root = Path::new(&path);
    let (version, stats) = probe.result(root, None, true);
    assert_eq!(stats.worktree, path);
    assert_eq!(stats.branch, "linux-only");
    let head = stats.baseline.unwrap();
    let dirty = stats.files.into_iter().map(|f| f.path).collect();
    assert_eq!(stats.additions, 2);
    let read = |query| reply(&probe.rx, probe.host.request(Request::ReadGit { cwd: path.clone(), query })).unwrap();
    let Reply::GitData(GitData::Worktrees(trees)) = read(GitQuery::Worktrees) else { panic!() };
    assert_eq!(trees.len(), 1);
    assert_eq!(trees[0].path, path);
    assert_eq!(read(GitQuery::VerifyWorktree(trees[0].clone())), Reply::GitData(GitData::Verified(trees[0].clone())));
    let diff = || {
        let Reply::GitData(GitData::Diff(d)) = read(GitQuery::Diff { worktree: path.clone(), path: "new file".into() }) else { panic!() };
        d
    };
    let before = diff();
    assert_eq!(before.lines.len(), 2);
    fixture.stdin.as_mut().unwrap().write_all(b"edit\n").unwrap();
    let (_, stats) = probe.result(root, Some(version), true);
    assert_eq!(stats.additions, 4);
    let after = diff();
    assert_eq!(after.lines.len(), 3);
    assert_ne!(before.stamp, after.stamp);
    let edit = AgentEdit { worktree: path.clone(), head, dirty, path: "tracked.txt".into(), other_paths: vec![], patches: vec!["@@ -1,2 +1,2 @@\n alpha\n-beta\n+gamma\n".into()] };
    let review = |action| {
        let request = Request::ReviewEdit { cwd: path.clone(), edit: Box::new(edit.clone()), action };
        let Reply::GitData(GitData::Edit(result)) = reply(&probe.rx, probe.host.request(request)).unwrap() else { panic!() };
        *result
    };
    let preview = review(EditAction::Preview);
    let EditResult::Preview { version, .. } = preview else { panic!("{preview:?}") };
    assert_eq!(review(EditAction::Decide(EditDecision::Reject, Box::new(version))), EditResult::Decided(EditDecision::Reject));
    shutdown(&probe.host, &probe.rx);
    assert!(fixture.wait().unwrap().success());
}

fn revision(root: &Path, name: &str) -> String {
    let output = Command::new("git").current_dir(root).args(["rev-parse", name]).output().unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

#[test]
fn review_targets_list_branches_and_recent_commits_within_bounds() {
    let sandbox = Temp::new("review-targets");
    let root = &sandbox.0;
    git(root, &["init", "-b", "main"]);
    let (host, rx) = start(true);
    let fetch = || match reply(&rx, host.request(Request::ReadGit { cwd: root.to_str().unwrap().into(), query: GitQuery::ReviewTargets })).unwrap() {
        Reply::GitData(GitData::ReviewTargets(targets)) => targets,
        other => panic!("{other:?}"),
    };
    let empty = fetch();
    assert!(empty.branches.is_empty() && empty.commits.is_empty() && !empty.partial);
    for index in 0..22 {
        git(root, &["commit", "--allow-empty", "-m", &format!("Правка {index}")]);
    }
    git(root, &["branch", "feature/index"]);
    let targets = fetch();
    let mut names = targets.branches.clone();
    names.sort();
    assert_eq!(names, ["feature/index", "main"]);
    assert_eq!(targets.commits.len(), 20);
    assert_eq!((targets.commits[0].sha.clone(), targets.commits[0].title.as_str()), (revision(root, "HEAD"), "Правка 21"));
    for index in 0..70 {
        git(root, &["update-ref", &format!("refs/heads/many-{index}"), "HEAD"]);
    }
    let targets = fetch();
    assert!(targets.partial && targets.branches.len() == 64);
    shutdown(&host, &rx);
}

#[test]
fn review_base_is_the_fork_point_from_the_default_branch() {
    let sandbox = Temp::new("review-base");
    let root = &sandbox.0;
    git(root, &["init", "-b", "main"]);
    let (host, rx) = start(true);
    let fetch = || match reply(&rx, host.request(Request::ReadGit { cwd: root.to_str().unwrap().into(), query: GitQuery::ReviewBase })) {
        Ok(Reply::GitData(GitData::ReviewBase(base))) => Ok((base.commit, base.against)),
        Err(error) => Err(error.kind),
        other => panic!("{other:?}"),
    };
    assert_eq!(fetch(), Err(HostErrorKind::NotFound));
    git(root, &["commit", "--allow-empty", "-m", "first"]);
    let first = revision(root, "HEAD");
    assert_eq!(fetch(), Ok((first.clone(), "main".into())));
    git(root, &["checkout", "-b", "work"]);
    git(root, &["commit", "--allow-empty", "-m", "change"]);
    git(root, &["checkout", "main"]);
    git(root, &["commit", "--allow-empty", "-m", "later"]);
    let later = revision(root, "HEAD");
    git(root, &["checkout", "work"]);
    assert_eq!(fetch(), Ok((first.clone(), "main".into())));
    git(root, &["update-ref", "refs/heads/master", &later]);
    assert_eq!(fetch(), Err(HostErrorKind::NotFound));
    git(root, &["update-ref", "refs/remotes/origin/trunk", &first]);
    git(root, &["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/trunk"]);
    assert_eq!(fetch(), Ok((first.clone(), "origin/trunk".into())));
    git(root, &["checkout", "-b", "left", &first]);
    git(root, &["commit", "--allow-empty", "-m", "left"]);
    git(root, &["checkout", "-b", "right", &first]);
    git(root, &["commit", "--allow-empty", "-m", "right"]);
    git(root, &["merge", "--no-ff", "-m", "right with left", "left"]);
    git(root, &["checkout", "left"]);
    git(root, &["merge", "--no-ff", "-m", "left with right", "right~1"]);
    git(root, &["update-ref", "refs/remotes/origin/trunk", "right"]);
    assert_eq!(fetch(), Err(HostErrorKind::NotFound));
    git(root, &["update-ref", "refs/remotes/origin/trunk", &first]);
    git(root, &["checkout", "--orphan", "other"]);
    git(root, &["commit", "--allow-empty", "-m", "unrelated"]);
    assert_eq!(fetch(), Err(HostErrorKind::NotFound));
    shutdown(&host, &rx);
}
