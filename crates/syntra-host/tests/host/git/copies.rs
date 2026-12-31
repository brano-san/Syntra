use super::*;
use syntra_core::command::Utility;
use std::collections::BTreeMap;
use syntra_core::git::{WorkingCopy, Worktree, BRANCH_EXISTS, COPY_BRANCH_ONLY, COPY_CONFLICT, COPY_FAILED, COPY_UNFINISHED};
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

    fn listed(&self, folder: &str) -> Option<WorkingCopy> {
        let Reply::GitData(GitData::Copies { root, copies }) = self.query(GitQuery::Copies).unwrap() else { panic!() };
        assert_eq!(Path::new(&root).canonicalize().unwrap(), self.root.canonicalize().unwrap());
        copies.into_iter().find(|copy| Path::new(&copy.tree.path).file_name().unwrap() == folder)
    }

    fn copy(&self, folder: &str) -> WorkingCopy {
        self.listed(folder).unwrap()
    }

    fn branches(&self) -> String {
        let output = Command::new("git").current_dir(&self.root).args(["for-each-ref", "--format=%(refname:short)", "refs/heads"]).output().unwrap();
        String::from_utf8(output.stdout).unwrap().trim().replace('\n', " ")
    }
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

fn contents(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut folders = vec![root.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path.clone());
                found.insert(path, Vec::new());
            } else {
                let bytes = fs::read(&path).unwrap();
                found.insert(path, bytes);
            }
        }
    }
    found
}

fn head(root: &Path, name: &str) -> String {
    let output = Command::new("git").current_dir(root).args(["rev-parse", name]).output().unwrap();
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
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

fn slow_checkout(repo: &Repo) {
    fs::write(repo.root.join(".gitattributes"), "file-*.txt filter=slow\n").unwrap();
    git(&repo.root, &["add", "."]);
    git(&repo.root, &["commit", "--quiet", "-m", "filter"]);
    git(&repo.root, &["config", "filter.slow.smudge", "if [ -f ../go ]; then touch ../ready; sleep 60; fi; touch ../go; cat"]);
    git(&repo.root, &["config", "filter.slow.clean", "cat"]);
}

fn request_when_ready(repo: &Repo, operation: Utility, before: impl FnOnce()) -> syntra_host::proto::RequestId {
    let ready = repo.sandbox.0.join("ready");
    let id = repo.host.request(Request::Utility { cwd: repo.root.to_str().unwrap().into(), operation });
    let deadline = std::time::Instant::now() + WAIT;
    while !ready.exists() {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(20));
    }
    before();
    id
}

fn cancel_when_ready(repo: &Repo, operation: Utility, before: impl FnOnce()) -> HostError {
    let id = request_when_ready(repo, operation, before);
    assert!(repo.host.send(ToHost::Cancel { id }));
    reply(&repo.rx, id).unwrap_err()
}

fn paused_checkout(repo: &Repo, attributes: &str, command: &str) {
    fs::write(repo.root.join(".gitattributes"), format!("{attributes}\n")).unwrap();
    git(&repo.root, &["add", "."]);
    git(&repo.root, &["commit", "--quiet", "-m", "filter"]);
    git(&repo.root, &["config", "filter.pause.smudge", &format!("touch ../ready; for i in $(seq 100); do if [ -f ../resume ]; then break; fi; sleep 0.1; done; {command}")]);
    git(&repo.root, &["config", "filter.pause.clean", "cat"]);
}

#[test]
fn a_file_created_before_git_writes_it_is_never_overwritten() {
    for workers in ["1", "4"] {
        let repo = Repo::new("early-file");
        git(&repo.root, &["config", "checkout.workers", workers]);
        git(&repo.root, &["config", "checkout.thresholdForParallelism", "0"]);
        fs::create_dir(repo.root.join("build")).unwrap();
        fs::write(repo.root.join("build/tracked"), "committed\n").unwrap();
        git(&repo.root, &["add", "--force", "build/tracked"]);
        paused_checkout(&repo, "file-0.txt filter=pause", "cat");
        let copy = repo.sandbox.0.join("main-topic");
        let id = request_when_ready(&repo, Utility::WorktreeBranch("topic".into()), || {
            fs::write(copy.join("file-7.txt"), "mine").unwrap();
            fs::create_dir_all(copy.join("build")).unwrap();
            let _ = fs::write(copy.join("build/tracked"), "mine");
            fs::write(repo.sandbox.0.join("resume"), "").unwrap();
        });
        assert_eq!(reply(&repo.rx, id).unwrap_err().to_string(), COPY_CONFLICT, "workers: {workers}");
        assert_eq!(fs::read_to_string(copy.join("file-7.txt")).unwrap(), "mine");
        assert_eq!(fs::read_to_string(copy.join("build/tracked")).unwrap(), "mine");
        assert_eq!(fs::read(copy.join("file-6.txt")).unwrap(), fs::read(repo.root.join("file-6.txt")).unwrap());
        assert_eq!(repo.branches(), "main topic");
        let left = repo.copy("main-topic");
        assert!(left.incomplete && !left.locked);
        assert!(syntra_host::unfinished_copy(copy.join("build").to_str().unwrap()));
        assert!(!syntra_host::unfinished_copy(repo.root.to_str().unwrap()));
        assert_eq!(repo.query(GitQuery::VerifyWorktree(left.tree)).unwrap_err().message, "Git worktree incomplete");
        shutdown(&repo.host, &repo.rx);
    }
}

#[test]
fn a_failing_required_filter_keeps_the_folder_and_files_added_to_it() {
    for (operation, branches) in [(Utility::WorktreeBranch("one".into()), "main one"), (Utility::Worktree("one".into()), "main")] {
        let repo = Repo::new("failed-filter");
        paused_checkout(&repo, "file-3.txt filter=pause", "false");
        git(&repo.root, &["config", "filter.pause.required", "true"]);
        let copy = repo.sandbox.0.join("main-one");
        let mut open = None;
        let id = request_when_ready(&repo, operation.clone(), || {
            write_own_files(&copy);
            open = Some(fs::File::open(copy.join("notes.txt")).unwrap());
            fs::write(repo.sandbox.0.join("resume"), "").unwrap();
        });
        assert_eq!(reply(&repo.rx, id).unwrap_err().to_string(), COPY_UNFINISHED);
        assert_eq!(repo.branches(), branches);
        assert!(repo.copy("main-one").incomplete);
        nothing_is_removed_later(repo, "main-one", operation);
        drop(open);
    }
}

#[test]
fn a_cancel_at_any_moment_reports_what_is_really_on_disk() {
    let repo = Repo::new("late-cancel");
    let started = std::time::Instant::now();
    repo.run(Utility::WorktreeBranch("whole".into())).unwrap();
    let whole = started.elapsed();
    let late = (0..24).map(|i| whole.saturating_sub(Duration::from_millis(36)) + Duration::from_millis(i * 3));
    for (i, delay) in (0..12).map(|i| whole * i / 12).chain(late).enumerate() {
        let name = format!("t{i}");
        let copy = repo.sandbox.0.join(format!("main-{name}"));
        let id = repo.host.request(Request::Utility { cwd: repo.root.to_str().unwrap().into(), operation: Utility::WorktreeBranch(name.clone()) });
        std::thread::sleep(delay);
        repo.host.send(ToHost::Cancel { id });
        let result = reply(&repo.rx, id);
        let branch = repo.branches().split(' ').any(|branch| branch == name);
        let unfinished = copy.exists().then(|| repo.listed(&format!("main-{name}")).is_none_or(|copy| copy.incomplete));
        if copy.join(".git").exists() {
            assert_eq!(Some(syntra_host::unfinished_copy(copy.to_str().unwrap())), unfinished, "{i}: {result:?}");
        }
        let expected = match &result {
            Ok(_) => (Some(false), true),
            Err(error) if error.kind == HostErrorKind::Cancelled => (None, false),
            Err(error) if error.to_string() == COPY_BRANCH_ONLY => (None, true),
            Err(error) if error.to_string() == COPY_UNFINISHED => (Some(true), true),
            Err(error) if error.to_string() == COPY_FAILED => (Some(false), true),
            Err(error) => panic!("{error:?}"),
        };
        assert_eq!((unfinished, branch), expected, "{i}: {result:?}");
    }
    shutdown(&repo.host, &repo.rx);
}

#[test]
fn a_new_copy_matches_git_worktree_add_and_runs_its_hook() {
    let repo = Repo::new("same-as-git");
    fs::write(repo.root.join(".gitattributes"), "*.crlf text eol=crlf\n*.up filter=up\n").unwrap();
    git(&repo.root, &["config", "filter.up.smudge", "tr a-z A-Z"]);
    git(&repo.root, &["config", "filter.up.clean", "tr A-Z a-z"]);
    for folder in ["deep", "outside"] {
        fs::create_dir(repo.root.join(folder)).unwrap();
        fs::write(repo.root.join(folder).join("text.up"), "text\n").unwrap();
    }
    fs::write(repo.root.join("line.crlf"), "line\n").unwrap();
    let library = repo.sandbox.0.join("library");
    fs::create_dir(&library).unwrap();
    git(&library, &["init", "--quiet"]);
    git(&library, &["commit", "--quiet", "--allow-empty", "-m", "library"]);
    git(&repo.root, &["-c", "protocol.file.allow=always", "submodule", "--quiet", "add", "../library", "lib"]);
    git(&repo.root, &["add", "."]);
    git(&repo.root, &["commit", "--quiet", "-m", "variety"]);
    install_hook(&repo, "echo \"$*\" > \"$PWD.hook\"; git rev-parse --show-toplevel > /dev/null");
    for sparse in [false, true] {
        if sparse {
            git(&repo.root, &["sparse-checkout", "set", "--cone", "deep"]);
        }
        let (ours, theirs) = (format!("ours-{sparse}"), format!("theirs-{sparse}"));
        repo.run(Utility::Worktree(ours.clone())).unwrap();
        let output = Command::new("git").current_dir(&repo.root).args(["worktree", "add", "--quiet", "--detach", &format!("../main-{theirs}")]).output().unwrap();
        assert!(output.status.success());
        let files = |name: &str| {
            let root = repo.sandbox.0.join(format!("main-{name}"));
            contents(&root).into_iter().filter(|(path, _)| !path.ends_with(".git") || path.is_dir()).map(|(path, bytes)| (path.strip_prefix(&root).unwrap().to_owned(), bytes)).collect::<Vec<_>>()
        };
        assert_eq!(files(&ours), files(&theirs), "sparse: {sparse}");
        assert_eq!(repo.sandbox.0.join(format!("main-{ours}/outside")).exists(), !sparse);
        let hook = |name: &str| fs::read_to_string(repo.sandbox.0.join(format!("main-{name}.hook"))).unwrap();
        assert_eq!(hook(&ours), hook(&theirs));
        assert!(hook(&ours).starts_with(&"0".repeat(40)));
        let copy = repo.sandbox.0.join(format!("main-{ours}"));
        let status = Command::new("git").current_dir(&copy).args(["status", "--porcelain"]).output().unwrap();
        assert!(status.status.success() && status.stdout.is_empty(), "{status:?}");
        let admin = repo.root.join(".git/worktrees").join(format!("main-{ours}"));
        assert!(!admin.join("index.lock").exists() && !admin.join("syntra-empty").exists());
    }
    shutdown(&repo.host, &repo.rx);
}

fn write_own_files(copy: &Path) {
    fs::write(copy.join("notes.txt"), "mine: new").unwrap();
    fs::write(copy.join("file-0.txt"), "mine: changed").unwrap();
    fs::create_dir(copy.join("build")).unwrap();
    fs::write(copy.join("build/output"), "mine: ignored").unwrap();
    fs::create_dir(copy.join("empty")).unwrap();
}

fn nothing_is_removed_later(repo: Repo, folder: &str, operation: Utility) {
    let copy = repo.sandbox.0.join(folder);
    let (before, branches, trees) = (contents(&copy), repo.branches(), repo.trees());
    for name in ["notes.txt", "file-0.txt", "build/output"] {
        assert!(fs::read_to_string(copy.join(name)).unwrap().starts_with("mine"), "{name}");
    }
    assert!(copy.join("empty").is_dir());
    let tree = repo.copy(folder).tree;
    let _ = repo.query(GitQuery::VerifyWorktree(tree));
    let paths = vec![(copy.to_str().unwrap().to_owned(), None), (repo.root.to_str().unwrap().to_owned(), None)];
    reply(&repo.rx, repo.host.request(Request::GitChanges { paths, include_untracked: true })).unwrap();
    assert_eq!(repo.run(operation).unwrap_err().kind, HostErrorKind::AlreadyExists);
    assert_eq!((repo.branches(), repo.trees()), (branches.clone(), trees));
    shutdown(&repo.host, &repo.rx);
    assert_eq!(contents(&copy), before);
    assert_eq!(repo.branches(), branches);
}

#[test]
fn cancelling_during_checkout_keeps_every_file_and_the_branch() {
    for (operation, folder, branches) in [(Utility::WorktreeBranch("topic/one".into()), "main-topic-one", "main topic/one"), (Utility::Worktree("one".into()), "main-one", "main")] {
        let repo = Repo::new("cancel-checkout");
        slow_checkout(&repo);
        let copy = repo.sandbox.0.join(folder);
        let error = cancel_when_ready(&repo, operation.clone(), || write_own_files(&copy));
        assert_eq!(error.to_string(), COPY_UNFINISHED);
        assert!(copy.join(".git").is_file());
        assert_eq!(repo.branches(), branches);
        let left = repo.copy(folder);
        assert!(left.incomplete);
        assert_eq!(repo.query(GitQuery::VerifyWorktree(left.tree)).unwrap_err().message, "Git worktree incomplete");
        nothing_is_removed_later(repo, folder, operation);
    }
}

#[test]
fn cancelling_in_a_hook_keeps_every_file_the_branch_and_its_commits() {
    let repo = Repo::new("cancel-hook");
    install_hook(&repo, "git -c user.name=A -c user.email=a@example.invalid commit --quiet --allow-empty -m moved\ntouch ../ready\nsleep 60");
    let copy = repo.sandbox.0.join("main-topic");
    let operation = Utility::WorktreeBranch("topic".into());
    let error = cancel_when_ready(&repo, operation.clone(), || write_own_files(&copy));
    assert_eq!(error.to_string(), COPY_FAILED);
    assert!((0..8).all(|i| copy.join(format!("file-{i}.txt")).is_file()));
    assert_eq!(repo.branches(), "main topic");
    assert_eq!(head(&repo.root, "topic~1"), head(&repo.root, "main"));
    let left = repo.copy("main-topic");
    assert!(!left.incomplete);
    assert_eq!(repo.query(GitQuery::VerifyWorktree(left.tree.clone())).unwrap(), Reply::GitData(GitData::Verified(left.tree)));
    nothing_is_removed_later(repo, "main-topic", operation);
}

#[test]
fn cancelling_before_the_folder_exists_keeps_the_new_branch_and_says_so() {
    let repo = Repo::new("cancel-branch");
    let hook = repo.root.join(".git/hooks/post-checkout");
    install_hook(&repo, "if [ \"$1\" = committed ]; then touch ../ready; sleep 60; fi");
    fs::rename(&hook, hook.with_file_name("reference-transaction")).unwrap();
    let error = cancel_when_ready(&repo, Utility::WorktreeBranch("topic".into()), || {});
    assert_eq!(error.to_string(), COPY_BRANCH_ONLY);
    assert!(!repo.sandbox.0.join("main-topic").exists());
    assert_eq!((repo.trees().len(), repo.branches().as_str()), (1, "main topic"));
    shutdown(&repo.host, &repo.rx);
}

#[test]
fn a_failing_hook_keeps_the_finished_copy_and_says_so() {
    let repo = Repo::new("failing-hook");
    install_hook(&repo, "mkdir build; echo mine > build/notes; exit 3");
    let error = repo.run(Utility::WorktreeBranch("topic".into())).unwrap_err();
    assert_eq!(error.to_string(), COPY_FAILED);
    let copy = repo.copy("main-topic");
    assert!(!copy.incomplete);
    assert_eq!(fs::read_to_string(Path::new(&copy.tree.path).join("build/notes")).unwrap(), "mine\n");
    shutdown(&repo.host, &repo.rx);
}

#[test]
fn an_unfinished_copy_is_never_accepted_even_after_unlocking() {
    let repo = Repo::new("unfinished");
    repo.run(Utility::Worktree("good".into())).unwrap();
    git(&repo.root, &["worktree", "lock", "--reason", "initializing the demo", "../main-good"]);
    let good = repo.copy("main-good");
    assert!(!good.incomplete && !good.main);
    assert_eq!(repo.query(GitQuery::VerifyWorktree(good.tree.clone())).unwrap(), Reply::GitData(GitData::Verified(good.tree)));
    repo.run(Utility::Worktree("part".into())).unwrap();
    let admin = repo.root.join(".git/worktrees/main-part");
    fs::remove_file(admin.join("index")).unwrap();
    for reason in [Some("initializing"), Some("initialisierend"), None] {
        match reason {
            Some(reason) => fs::write(admin.join("locked"), reason).unwrap(),
            None => git(&repo.root, &["worktree", "unlock", "../main-part"]),
        }
        let part = repo.copy("main-part");
        assert!(part.incomplete, "{reason:?}");
        assert_eq!(repo.query(GitQuery::VerifyWorktree(part.tree)).unwrap_err().message, "Git worktree incomplete");
    }
    let main = repo.copy("main");
    assert!(main.main && !main.incomplete);
    shutdown(&repo.host, &repo.rx);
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
