use super::*;
use syntra_core::command::Utility;
use syntra_core::git::{leaves_folder, Kept, WorkingCopy, Worktree, BRANCH_EXISTS, COPY_CANCELLED, COPY_FAILED};
use syntra_host::proto::{HostError, HostErrorKind, ToHost};

struct Repo {
    sandbox: Temp,
    root: PathBuf,
    host: HostHandle,
    rx: Receiver<HostEvent>,
}

impl Repo {
    fn new(name: &str) -> Self {
        let sandbox = Temp::new(name);
        let root = sandbox.0.join("main");
        fs::create_dir(&root).unwrap();
        git(&root, &["init", "--quiet", "-b", "main"]);
        git(&root, &["config", "core.autocrlf", "false"]);
        for i in 0..8 {
            fs::write(root.join(format!("file-{i}.txt")), format!("line one of {i}\nline two of {i}\n")).unwrap();
        }
        fs::write(root.join(".gitignore"), "build/\n").unwrap();
        git(&root, &["add", "."]);
        git(&root, &["commit", "--quiet", "-m", "base"]);
        let (host, rx) = start(true);
        Self { sandbox, root, host, rx }
    }

    fn run(&self, operation: Utility) -> Result<String, HostError> {
        match reply(&self.rx, self.host.request(Request::Utility { cwd: self.root.to_str().unwrap().into(), operation }))? {
            Reply::Text { text, .. } => Ok(text.to_string()),
            other => panic!("{other:?}"),
        }
    }

    fn query(&self, query: GitQuery) -> Result<Reply, HostError> {
        reply(&self.rx, self.host.request(Request::ReadGit { cwd: self.root.to_str().unwrap().into(), query }))
    }

    fn trees(&self) -> Vec<Worktree> {
        let Reply::GitData(GitData::Worktrees(trees)) = self.query(GitQuery::Worktrees).unwrap() else { panic!() };
        trees
    }

    fn tree(&self, folder: &str) -> Worktree {
        self.trees().into_iter().find(|tree| Path::new(&tree.path).file_name().unwrap() == folder).unwrap()
    }

    fn copy(&self, folder: &str) -> WorkingCopy {
        let Reply::GitData(GitData::Copies { root, copies }) = self.query(GitQuery::Copies).unwrap() else { panic!() };
        assert_eq!(Path::new(&root).canonicalize().unwrap(), self.root.canonicalize().unwrap());
        copies.into_iter().find(|copy| Path::new(&copy.tree.path).file_name().unwrap() == folder).unwrap()
    }

    fn branches(&self) -> String {
        let output = Command::new("git").current_dir(&self.root).args(["for-each-ref", "--format=%(refname:short)", "refs/heads"]).output().unwrap();
        String::from_utf8(output.stdout).unwrap().trim().replace('\n', " ")
    }

    fn refuse(&self, folder: &str, kept: Kept) {
        let error = self.run(Utility::RemoveWorktree(self.tree(folder))).unwrap_err();
        assert_eq!((error.message.as_str(), error.to_string().as_str()), (kept.reason(), kept.phrase()));
        assert!(leaves_folder(&error.to_string()));
        let copy = self.sandbox.0.join(folder);
        assert!(copy.join(".git").is_file());
        for name in ["file-0.txt", "file-3.txt", "file-4.txt"] {
            assert!(copy.join(name).is_file(), "{name}");
        }
    }

    fn interrupt(&self, folder: &str) {
        let marker = self.root.join(".git/worktrees").join(folder);
        fs::write(marker.join("locked"), "initializing").unwrap();
        fs::remove_file(marker.join("index")).unwrap();
        let copy = self.sandbox.0.join(folder);
        fs::remove_file(copy.join("file-7.txt")).unwrap();
        fs::write(copy.join("file-6.txt"), "line one").unwrap();
        fs::write(copy.join("file-5.txt"), "").unwrap();
    }
}

#[test]
fn an_unfinished_copy_is_reported_and_never_accepted_while_a_user_lock_is() {
    let repo = Repo::new("unfinished");
    repo.run(Utility::Worktree("good".into())).unwrap();
    repo.run(Utility::Worktree("part".into())).unwrap();
    git(&repo.root, &["worktree", "lock", "--reason", "initializing the demo", "../main-good"]);
    repo.interrupt("main-part");
    let good = repo.copy("main-good");
    assert!(good.created && !good.incomplete && !good.main);
    let good = good.tree;
    assert_eq!(repo.query(GitQuery::VerifyWorktree(good.clone())).unwrap(), Reply::GitData(GitData::Verified(good)));
    let part = repo.copy("main-part");
    assert!(part.created && part.incomplete);
    let part = part.tree;
    assert_eq!(repo.query(GitQuery::VerifyWorktree(part)).unwrap_err().message, "Git worktree incomplete");
    let main = repo.copy("main");
    assert!(main.main && !main.created);
    repo.refuse("main-good", Kept::Locked);
    shutdown(&repo.host, &repo.rx);
}

#[test]
fn an_unfinished_copy_is_removed_only_while_it_holds_nothing_but_git_files() {
    let repo = Repo::new("remove-unfinished");
    repo.run(Utility::WorktreeBranch("topic/one".into())).unwrap();
    let folder = "main-topic-one";
    let copy = repo.sandbox.0.join(folder);
    repo.interrupt(folder);
    for (name, text) in [("notes.txt", "mine"), ("build/output.txt", "ignored"), ("file-1.txt", "changed by hand")] {
        let path = copy.join(name);
        let before = fs::read(&path).ok();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        repo.refuse(folder, Kept::Files);
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        match before {
            Some(bytes) => fs::write(&path, bytes).unwrap(),
            None => fs::remove_file(&path).unwrap(),
        }
        let _ = fs::remove_dir(copy.join("build"));
    }
    repo.run(Utility::RemoveWorktree(repo.tree(folder))).unwrap();
    assert!(!copy.exists());
    assert_eq!(repo.trees().len(), 1);
    assert_eq!(repo.branches(), "main topic/one");
    assert_eq!(fs::read_dir(repo.root.join(".git/worktrees")).map_or(0, Iterator::count), 0);
    shutdown(&repo.host, &repo.rx);
}

#[test]
fn cancelling_a_slow_checkout_leaves_no_folder_and_no_branch() {
    let repo = Repo::new("cancel");
    fs::write(repo.root.join(".gitattributes"), "*.txt filter=slow\n").unwrap();
    git(&repo.root, &["add", "."]);
    git(&repo.root, &["commit", "--quiet", "-m", "filter"]);
    git(&repo.root, &["config", "filter.slow.smudge", "sleep 1; cat"]);
    git(&repo.root, &["config", "filter.slow.clean", "cat"]);
    let copy = repo.sandbox.0.join("main-slow");
    let id = repo.host.request(Request::Utility { cwd: repo.root.to_str().unwrap().into(), operation: Utility::WorktreeBranch("slow".into()) });
    let deadline = std::time::Instant::now() + WAIT;
    while !copy.join("file-1.txt").exists() {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(repo.host.send(ToHost::Cancel { id }));
    let error = reply(&repo.rx, id).unwrap_err();
    assert_eq!((error.kind, error.to_string().as_str()), (HostErrorKind::Cancelled, COPY_CANCELLED));
    assert!(!copy.exists());
    assert_eq!(repo.trees().len(), 1);
    assert_eq!(repo.branches(), "main");
    shutdown(&repo.host, &repo.rx);
}

#[test]
fn a_copy_gets_its_own_branch_and_name_conflicts_are_explained() {
    let repo = Repo::new("branch");
    let path = repo.run(Utility::WorktreeBranch("feature/one".into())).unwrap();
    let copy = repo.sandbox.0.join("main-feature-one");
    assert_eq!(Path::new(&path).canonicalize().unwrap(), copy.canonicalize().unwrap());
    assert_eq!(repo.tree("main-feature-one").branch.as_deref(), Some("feature/one"));
    fs::write(copy.join("file-0.txt"), "copy\n").unwrap();
    fs::write(repo.root.join("file-0.txt"), "original\n").unwrap();
    assert_eq!(fs::read_to_string(copy.join("file-0.txt")).unwrap(), "copy\n");
    git(&repo.root, &["branch", "taken"]);
    for name in ["taken", "feature", "taken/deeper"] {
        let error = repo.run(Utility::WorktreeBranch(name.into())).unwrap_err();
        assert_eq!(error.to_string(), BRANCH_EXISTS, "{name}");
    }
    for name in ["", "-b", "a..b", "a//b", "a/", "/a", "a.lock", ".a", "a b", "HEAD", "a:b", "a\\b"] {
        assert_eq!(repo.run(Utility::WorktreeBranch(name.into())).unwrap_err().message, "invalid branch name", "{name}");
    }
    assert_eq!(repo.branches(), "feature/one main taken");
    assert_eq!(fs::read_dir(&repo.sandbox.0).unwrap().count(), 2);
    shutdown(&repo.host, &repo.rx);
}

#[test]
fn removal_refuses_every_kind_of_unsaved_work_and_keeps_the_branch() {
    let repo = Repo::new("retire");
    repo.run(Utility::WorktreeBranch("topic".into())).unwrap();
    let folder = "main-topic";
    let copy = repo.sandbox.0.join(folder);
    git(&repo.root, &["config", "status.showUntrackedFiles", "no"]);
    fs::write(copy.join("notes.txt"), "new").unwrap();
    repo.refuse(folder, Kept::Files);
    git(&copy, &["add", "notes.txt"]);
    repo.refuse(folder, Kept::Staged);
    let stale = repo.tree(folder);
    git(&copy, &["commit", "--quiet", "-m", "local work"]);
    assert_eq!(repo.run(Utility::RemoveWorktree(stale)).unwrap_err().message, "invalid or changed Git selection");
    repo.refuse(folder, Kept::Commits);
    git(&copy, &["checkout", "--quiet", "--detach"]);
    git(&repo.root, &["branch", "-D", "topic"]);
    repo.refuse(folder, Kept::Commits);
    git(&copy, &["checkout", "--quiet", "-b", "topic"]);
    git(&repo.root, &["merge", "--quiet", "--ff-only", "topic"]);
    fs::write(copy.join("file-2.txt"), "edited").unwrap();
    repo.refuse(folder, Kept::Files);
    git(&copy, &["checkout", "--", "file-2.txt"]);
    fs::create_dir(copy.join("build")).unwrap();
    fs::write(copy.join("build/output"), "ignored").unwrap();
    repo.refuse(folder, Kept::Files);
    assert_eq!(fs::read_to_string(copy.join("build/output")).unwrap(), "ignored");
    fs::remove_dir_all(copy.join("build")).unwrap();
    let main = repo.tree("main");
    assert_eq!(repo.run(Utility::RemoveWorktree(main)).unwrap_err().message, "Git main worktree");
    repo.run(Utility::RemoveWorktree(repo.tree(folder))).unwrap();
    assert!(!copy.exists());
    assert_eq!(repo.branches(), "main topic");
    assert!(repo.root.join("notes.txt").is_file());
    shutdown(&repo.host, &repo.rx);
}

fn head(root: &Path, name: &str) -> String {
    let output = Command::new("git").current_dir(root).args(["rev-parse", name]).output().unwrap();
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn mark_unfinished(repo: &Repo, folder: &str) {
    fs::write(repo.root.join(".git/worktrees").join(folder).join("locked"), "initializing").unwrap();
}

#[test]
fn another_repository_in_the_place_of_a_copy_is_never_touched() {
    for unfinished in [true, false] {
        let repo = Repo::new("foreign");
        repo.run(Utility::Worktree("one".into())).unwrap();
        let copy = repo.sandbox.0.join("main-one");
        if unfinished {
            mark_unfinished(&repo, "main-one");
        }
        let tree = repo.tree("main-one");
        fs::remove_dir_all(&copy).unwrap();
        fs::create_dir(&copy).unwrap();
        git(&copy, &["init", "--quiet"]);
        git(&copy, &["commit", "--quiet", "--allow-empty", "-m", "someone else"]);
        let other = head(&copy, "HEAD");
        assert_eq!(repo.run(Utility::RemoveWorktree(tree)).unwrap_err().message, Kept::Foreign.reason());
        assert_eq!(head(&copy, "HEAD"), other, "unfinished: {unfinished}");
        shutdown(&repo.host, &repo.rx);
    }
}

#[test]
fn staged_changes_in_the_real_index_keep_an_unfinished_copy() {
    let repo = Repo::new("staged");
    repo.run(Utility::Worktree("one".into())).unwrap();
    let copy = repo.sandbox.0.join("main-one");
    let original = fs::read(copy.join("file-1.txt")).unwrap();
    fs::write(copy.join("file-1.txt"), "staged only\n").unwrap();
    git(&copy, &["add", "file-1.txt"]);
    fs::write(copy.join("file-1.txt"), original).unwrap();
    mark_unfinished(&repo, "main-one");
    repo.refuse("main-one", Kept::Staged);
    assert_eq!(head(&copy, ":file-1.txt").len(), 40);
    assert_ne!(head(&copy, ":file-1.txt"), head(&copy, "HEAD:file-1.txt"));
    shutdown(&repo.host, &repo.rx);
}

#[test]
fn a_commit_known_only_to_an_unfinished_copy_is_kept() {
    let repo = Repo::new("detached");
    repo.run(Utility::Worktree("one".into())).unwrap();
    let copy = repo.sandbox.0.join("main-one");
    fs::write(copy.join("file-1.txt"), "committed here\n").unwrap();
    git(&copy, &["commit", "--quiet", "-am", "only here"]);
    mark_unfinished(&repo, "main-one");
    repo.refuse("main-one", Kept::Commits);
    assert_eq!(fs::read_to_string(copy.join("file-1.txt")).unwrap(), "committed here\n");
    shutdown(&repo.host, &repo.rx);
}

fn install_hook(repo: &Repo, script: &str) {
    let hook = repo.root.join(".git/hooks/post-checkout");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(&hook, format!("#!/bin/sh\n{script}\n")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

fn cancel_in_hook(repo: &Repo, script: &str) -> HostError {
    let ready = repo.sandbox.0.join("ready");
    install_hook(repo, &format!("{script}\ntouch ../ready\nsleep 60"));
    let id = repo.host.request(Request::Utility { cwd: repo.root.to_str().unwrap().into(), operation: Utility::WorktreeBranch("topic".into()) });
    let deadline = std::time::Instant::now() + WAIT;
    while !ready.exists() {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(repo.host.send(ToHost::Cancel { id }));
    reply(&repo.rx, id).unwrap_err()
}

#[test]
fn files_added_while_a_hook_runs_survive_cancellation() {
    for script in ["mkdir build; echo mine > build/notes", "echo mine > notes", "echo mine >> file-1.txt", "echo mine > file-2.txt; git update-index --assume-unchanged file-2.txt"] {
        let repo = Repo::new("hook");
        let error = cancel_in_hook(&repo, script);
        assert_eq!(error.message, Kept::Files.reason(), "{script}");
        let copy = repo.sandbox.0.join("main-topic");
        let kept = ["build/notes", "notes", "file-1.txt", "file-2.txt"].iter().filter_map(|name| fs::read_to_string(copy.join(name)).ok()).any(|text| text.contains("mine"));
        assert!(kept, "{script}");
        shutdown(&repo.host, &repo.rx);
    }
}

#[test]
fn cancelling_in_a_hook_that_added_nothing_removes_the_copy_and_the_branch() {
    let repo = Repo::new("clean-hook");
    let error = cancel_in_hook(&repo, ":");
    assert_eq!((error.kind, error.to_string().as_str()), (HostErrorKind::Cancelled, COPY_CANCELLED));
    assert!(!repo.sandbox.0.join("main-topic").exists());
    assert_eq!((repo.trees().len(), repo.branches().as_str()), (1, "main"));
    shutdown(&repo.host, &repo.rx);
}

#[test]
fn a_branch_moved_or_used_elsewhere_is_kept_after_cancellation() {
    let repo = Repo::new("moved-branch");
    let error = cancel_in_hook(&repo, "git -c user.name=A -c user.email=a@example.invalid commit --quiet --allow-empty -m moved; git -c core.hooksPath=/dev/null checkout --quiet --detach HEAD~1; git update-ref -d ORIG_HEAD");
    assert!(leaves_folder(&error.to_string()), "{error:?}");
    assert_eq!(repo.branches(), "main topic");
    assert_ne!(head(&repo.root, "topic"), head(&repo.root, "main"));
    shutdown(&repo.host, &repo.rx);
}

#[test]
fn a_failing_hook_keeps_the_finished_copy_and_says_so() {
    let repo = Repo::new("failing-hook");
    install_hook(&repo, "mkdir build; echo mine > build/notes; exit 3");
    let error = repo.run(Utility::WorktreeBranch("topic".into())).unwrap_err();
    assert_eq!(error.to_string(), COPY_FAILED);
    let copy = repo.copy("main-topic");
    assert!(copy.created && !copy.incomplete);
    assert_eq!(fs::read_to_string(Path::new(&copy.tree.path).join("build/notes")).unwrap(), "mine\n");
    repo.refuse("main-topic", Kept::Files);
    shutdown(&repo.host, &repo.rx);
}

#[test]
fn a_copy_syntra_did_not_create_is_never_removed() {
    let repo = Repo::new("by-hand");
    git(&repo.root, &["worktree", "add", "--quiet", "-b", "hand", "../main-hand"]);
    assert!(!repo.copy("main-hand").created);
    repo.refuse("main-hand", Kept::Unproven);
    repo.run(Utility::Worktree("one".into())).unwrap();
    assert!(repo.copy("main-one").created);
    fs::copy(repo.root.join(".git/worktrees/main-one/syntra-copy"), repo.root.join(".git/worktrees/main-hand/syntra-copy")).unwrap();
    assert!(!repo.copy("main-hand").created);
    repo.refuse("main-hand", Kept::Foreign);
    shutdown(&repo.host, &repo.rx);
}

#[test]
fn data_git_status_does_not_show_keeps_a_copy() {
    let repo = Repo::new("hidden");
    repo.run(Utility::Worktree("one".into())).unwrap();
    let folder = "main-one";
    let copy = repo.sandbox.0.join(folder);
    let admin = repo.root.join(".git/worktrees").join(folder);
    let base = head(&copy, "HEAD");
    let original = fs::read(copy.join("file-1.txt")).unwrap();

    fs::write(admin.join("MERGE_HEAD"), format!("{base}\n")).unwrap();
    repo.refuse(folder, Kept::Operation);
    fs::remove_file(admin.join("MERGE_HEAD")).unwrap();

    for flag in ["assume-unchanged", "skip-worktree"] {
        git(&copy, &["update-index", &format!("--{flag}"), "file-1.txt"]);
        fs::write(copy.join("file-1.txt"), "hidden edit\n").unwrap();
        repo.refuse(folder, Kept::Files);
        assert_eq!(fs::read_to_string(copy.join("file-1.txt")).unwrap(), "hidden edit\n");
        fs::write(copy.join("file-1.txt"), &original).unwrap();
        git(&copy, &["update-index", &format!("--no-{flag}"), "file-1.txt"]);
    }

    git(&copy, &["commit", "--quiet", "--allow-empty", "-m", "dropped"]);
    let dropped = head(&copy, "HEAD");
    git(&copy, &["reset", "--quiet", "--hard", &base]);
    repo.refuse(folder, Kept::Commits);
    git(&repo.root, &["branch", "saved", &dropped]);

    fs::create_dir(copy.join("empty")).unwrap();
    repo.refuse(folder, Kept::Files);
    fs::remove_dir(copy.join("empty")).unwrap();

    git(&repo.root, &["worktree", "lock", "--reason", "mine", "../main-one"]);
    repo.refuse(folder, Kept::Locked);
    git(&repo.root, &["worktree", "unlock", "../main-one"]);

    repo.run(Utility::RemoveWorktree(repo.tree(folder))).unwrap();
    assert!(!copy.exists());
    shutdown(&repo.host, &repo.rx);
}

#[cfg(unix)]
fn link_folder(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[cfg(windows)]
fn link_folder(target: &Path, link: &Path) {
    let output = Command::new("cmd").args(["/c", "mklink", "/J"]).args([link, target]).output().unwrap();
    assert!(output.status.success(), "{output:?}");
}

#[test]
fn links_inside_and_above_a_copy_never_lead_to_foreign_files() {
    let repo = Repo::new("links");
    repo.run(Utility::Worktree("one".into())).unwrap();
    let copy = repo.sandbox.0.join("main-one");
    let outside = repo.sandbox.0.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("precious"), "keep").unwrap();

    link_folder(&outside, &copy.join("inside"));
    repo.refuse("main-one", Kept::Files);
    fs::remove_dir(copy.join("inside")).or_else(|_| fs::remove_file(copy.join("inside"))).unwrap();

    let tree = repo.tree("main-one");
    let moved = repo.sandbox.0.join("moved");
    fs::rename(&copy, &moved).unwrap();
    link_folder(&moved, &copy);
    assert_eq!(repo.run(Utility::RemoveWorktree(tree)).unwrap_err().message, Kept::Foreign.reason());
    assert!(moved.join("file-1.txt").is_file());
    assert_eq!(fs::read_to_string(outside.join("precious")).unwrap(), "keep");
    shutdown(&repo.host, &repo.rx);
}

#[test]
fn an_initialised_submodule_keeps_a_copy() {
    let repo = Repo::new("module");
    let library = repo.sandbox.0.join("library");
    fs::create_dir(&library).unwrap();
    git(&library, &["init", "--quiet"]);
    git(&library, &["commit", "--quiet", "--allow-empty", "-m", "library"]);
    git(&repo.root, &["-c", "protocol.file.allow=always", "submodule", "--quiet", "add", "../library", "lib"]);
    git(&repo.root, &["commit", "--quiet", "-m", "module"]);
    repo.run(Utility::Worktree("one".into())).unwrap();
    repo.run(Utility::Worktree("two".into())).unwrap();
    let copy = repo.sandbox.0.join("main-one");
    git(&copy, &["-c", "protocol.file.allow=always", "submodule", "--quiet", "update", "--init"]);
    assert!(copy.join("lib/.git").exists());
    repo.refuse("main-one", Kept::Operation);
    assert!(copy.join("lib/.git").exists());
    repo.run(Utility::RemoveWorktree(repo.tree("main-two"))).unwrap();
    assert!(!repo.sandbox.0.join("main-two").exists());
    shutdown(&repo.host, &repo.rx);
}

#[test]
fn a_copy_open_in_another_program_is_kept() {
    let repo = Repo::new("busy");
    repo.run(Utility::Worktree("one".into())).unwrap();
    let copy = repo.sandbox.0.join("main-one");
    let file = fs::File::open(copy.join("file-1.txt")).unwrap();
    repo.refuse("main-one", Kept::Busy);
    drop(file);
    let mut child = Command::new(if cfg!(windows) { "ping" } else { "sleep" }).args(if cfg!(windows) { ["-n", "60", "127.0.0.1"].as_slice() } else { ["60"].as_slice() }).stdout(Stdio::null()).current_dir(&copy).spawn().unwrap();
    repo.refuse("main-one", Kept::Busy);
    child.kill().unwrap();
    child.wait().unwrap();
    repo.run(Utility::RemoveWorktree(repo.tree("main-one"))).unwrap();
    assert!(!copy.exists());
    shutdown(&repo.host, &repo.rx);
}

#[test]
fn a_watched_copy_with_filtered_files_is_removed() {
    let repo = Repo::new("filtered");
    fs::write(repo.root.join(".gitattributes"), "*.txt filter=loud text eol=crlf\n").unwrap();
    git(&repo.root, &["config", "filter.loud.smudge", "tr a-z A-Z"]);
    git(&repo.root, &["config", "filter.loud.clean", "tr A-Z a-z"]);
    fs::create_dir_all(repo.root.join("deep/er")).unwrap();
    fs::write(repo.root.join("deep/er/more file.txt"), "text\n").unwrap();
    git(&repo.root, &["add", "."]);
    git(&repo.root, &["commit", "--quiet", "-m", "filter"]);
    repo.run(Utility::Worktree("one".into())).unwrap();
    let copy = repo.sandbox.0.join("main-one");
    assert!(fs::read_to_string(copy.join("file-1.txt")).unwrap().starts_with("LINE ONE OF 1\r\n"));
    let paths = vec![(copy.to_str().unwrap().to_owned(), None)];
    reply(&repo.rx, repo.host.request(Request::GitChanges { paths, include_untracked: true })).unwrap();
    fs::write(copy.join("file-1.txt"), "line one of 1\r\nline two of 1\r\n").unwrap();
    repo.refuse("main-one", Kept::Files);
    fs::write(copy.join("file-1.txt"), "LINE ONE OF 1\r\nLINE TWO OF 1\r\n").unwrap();
    repo.run(Utility::RemoveWorktree(repo.tree("main-one"))).unwrap();
    assert!(!copy.exists());
    shutdown(&repo.host, &repo.rx);
}

#[test]
fn work_that_appears_between_the_check_and_the_removal_is_kept() {
    let mut cases = vec![
        (":", None),
        ("echo mine > new", Some("new")),
        ("echo mine > deep/new", Some("deep/new")),
        ("echo mine > file-1.txt", Some("file-1.txt")),
        ("echo mine >> deep/other.txt", Some("deep/other.txt")),
        ("env -u GIT_INDEX_FILE git -c user.name=A -c user.email=a@example.invalid commit --quiet --allow-empty -m late", None),
    ];
    if cfg!(unix) {
        cases.push(("cp -r ../main-one ../twin; mv ../main-one ../moved; mv ../twin ../main-one; echo mine > ../main-one/new", Some("new")));
    }
    for (script, kept) in cases {
        let repo = Repo::new("race");
        fs::write(repo.root.join(".gitattributes"), "zz.txt filter=race\n").unwrap();
        fs::create_dir(repo.root.join("deep")).unwrap();
        fs::write(repo.root.join("deep/other.txt"), "other\n").unwrap();
        fs::write(repo.root.join("zz.txt"), "last\n").unwrap();
        git(&repo.root, &["add", "."]);
        git(&repo.root, &["commit", "--quiet", "-m", "race"]);
        git(&repo.root, &["config", "filter.race.smudge", "if [ -f ../trigger ]; then sh ../trigger; fi; cat"]);
        repo.run(Utility::Worktree("one".into())).unwrap();
        let copy = repo.sandbox.0.join("main-one");
        fs::write(repo.sandbox.0.join("trigger"), script).unwrap();
        let result = repo.run(Utility::RemoveWorktree(repo.tree("main-one")));
        if script == ":" {
            result.unwrap();
            assert!(!copy.exists());
        } else {
            assert!(leaves_folder(&result.expect_err(script).to_string()), "{script}");
            assert!(copy.join(".git").is_file(), "{script}");
            if let Some(name) = kept {
                assert!(fs::read_to_string(copy.join(name)).unwrap().contains("mine"), "{script}");
            } else {
                assert_ne!(head(&copy, "HEAD"), head(&repo.root, "HEAD"));
            }
        }
        shutdown(&repo.host, &repo.rx);
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
struct OldWorktree {
    path: String,
    head: String,
    branch: Option<String>,
}

#[test]
fn a_protocol_8_client_gets_the_exact_old_worktree_format() {
    let repo = Repo::new("old-client");
    repo.run(Utility::Worktree("one".into())).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_syntra-hostd")).arg("serve").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let (mut input, mut output) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
    input.write_all(&[MAGIC.as_slice(), &1u16.to_le_bytes(), &8u16.to_le_bytes()].concat()).unwrap();
    let mut hello = [0; 6];
    output.read_exact(&mut hello).unwrap();
    assert_eq!(hello[4..], 8u16.to_le_bytes());
    let mut frame = || {
        let mut size = [0; 4];
        output.read_exact(&mut size).unwrap();
        let mut body = vec![0; u32::from_le_bytes(size) as usize];
        output.read_exact(&mut body).unwrap();
        body
    };
    frame();
    let cwd = repo.root.to_str().unwrap();
    let mut send = |body: Vec<u8>| input.write_all(&[(body.len() as u32).to_le_bytes().as_slice(), &body].concat()).unwrap();
    send(postcard::to_stdvec(&(5u32, 1u64, 11u32, cwd, 0u32)).unwrap());
    let (head, rest) = postcard::take_from_bytes::<(u32, u64, u32, u32, u32, Vec<OldWorktree>)>(&frame()).map(|(head, rest)| (head, rest.len())).unwrap();
    assert_eq!(((head.0, head.1, head.2, head.3, head.4), head.5.len(), rest), ((7, 1, 0, 10, 0), 2, 0));
    let tree = head.5[1].clone();
    assert!(tree.path.ends_with("main-one"));
    send(postcard::to_stdvec(&(5u32, 2u64, 11u32, cwd, 1u32, &tree)).unwrap());
    let body = frame();
    let ((_, _, status, _, kind, verified), rest) = postcard::take_from_bytes::<(u32, u64, u32, u32, u32, OldWorktree)>(&body).unwrap();
    assert_eq!((status, kind, verified, rest.len()), (0, 1, tree, 0));
    drop(input);
    child.wait().unwrap();
    shutdown(&repo.host, &repo.rx);
}
