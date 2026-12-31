use super::*;
use sha2::{Digest, Sha256};
use std::io::Write;

const OLD: &[u8] = b"original";
const NEW: &[u8] = b"signed update";
const PROBE: &str = "update::install::tests::replacement_process";

struct Fixture {
    dir: PathBuf,
    exe: PathBuf,
}

fn private(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    #[cfg(windows)]
    let _ = path;
}

impl Fixture {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("syntra-install-{:032x}", files::nonce().unwrap()));
        fs::create_dir(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        let bin = dir.join("bin");
        fs::create_dir(&bin).unwrap();
        private(&bin);
        for name in ["assets/syntra.desktop", "scripts/install-linux.sh"] {
            fs::create_dir(dir.join(name).parent().unwrap()).unwrap();
            fs::write(dir.join(name), []).unwrap();
        }
        let exe = bin.join(format!("syntra{}", std::env::consts::EXE_SUFFIX));
        fs::write(&exe, OLD).unwrap();
        private(&exe);
        Self { dir, exe }
    }
    fn root(&self) -> &Path {
        self.exe.parent().unwrap()
    }
    fn open(&self) -> Installation {
        Installation::at(self.exe.clone(), None, probe, || {}).unwrap()
    }
    fn tx(&self) -> (Record, PathBuf) {
        let local = self.open().0.unwrap();
        let ticket = Record { schema: 1, id: files::nonce().unwrap(), from: Sha256::digest(OLD).into(), to: Sha256::digest(NEW).into() };
        let staged = local.staged(ticket.id);
        fs::write(&staged, NEW).unwrap();
        private(&staged);
        files::publish(self.root(), &ticket).unwrap();
        (ticket, staged)
    }
    fn interrupt(&self) -> Record {
        let (ticket, staged) = self.tx();
        fs::hard_link(&self.exe, ticket.backup(self.root())).unwrap();
        fs::rename(staged, &self.exe).unwrap();
        ticket
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if self.dir.parent() == std::env::temp_dir().canonicalize().ok().as_deref() && self.dir.file_name().unwrap().to_string_lossy().starts_with("syntra-install-") {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}

fn probe(path: &Path, token: Result<u128, Failure>) -> Result<Child, Failure> {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args(["--exact", "no_test_here", "--quiet"]);
    if let Err(reason) = token {
        let seat = lock_file(&path.parent().unwrap().join(USERS)).unwrap();
        seat.try_lock_shared().unwrap();
        assert_eq!(fs::read(path).unwrap(), OLD);
        fs::write(path.with_extension("relaunched"), format!("{reason:?}")).unwrap();
    }
    command.spawn().map_err(io)
}

fn refuse_new(path: &Path, token: Result<u128, Failure>) -> Result<Child, Failure> {
    if token.is_ok() {
        Err(Failure::Restart)
    } else {
        probe(path, token)
    }
}

fn staged(install: &Installation) -> PathBuf {
    let path = install.candidate().unwrap();
    assert!(!path.exists());
    fs::write(&path, NEW).unwrap();
    private(&path);
    install.seal(&path, Sha256::digest(NEW).into()).unwrap();
    path
}

#[test]
fn detects_managed_and_competing_instances() {
    let f = Fixture::new();
    let first = f.open();
    let second = f.open();
    assert_ne!(first.candidate().unwrap(), second.candidate().unwrap());
    drop(second);
    let path = staged(&first);
    let _concurrent = f.open();
    assert_eq!(first.0.as_ref().unwrap().install(&path, probe), Err(Failure::Busy));
    assert_eq!(fs::read(&f.exe).unwrap(), OLD);
    fs::write(f.root().join(".syntra-managed"), []).unwrap();
    let managed = f.open();
    assert!(managed.managed());
    assert_eq!(managed.candidate(), Err(Failure::Unsupported));
    #[cfg(windows)]
    for key in ["WindowsApps", "Scoop", "WinGet", "Chocolatey", "Program Files"] {
        assert!(!files::unmanaged(&f.dir.join(key).join("syntra.exe")));
    }
    #[cfg(unix)]
    assert_eq!(files::updatable(Path::new("/usr/bin/syntra"), None), Err(None));
}

#[test]
fn rejects_partial_replaced_and_foreign_paths_before_publish() {
    let f = Fixture::new();
    let install = f.open();
    let path = install.candidate().unwrap();
    fs::write(&path, b"partial").unwrap();
    private(&path);
    assert_eq!(install.seal(&f.exe, Sha256::digest(OLD).into()), Err(Failure::Invalid));
    assert_eq!(install.seal(&path, Sha256::digest(NEW).into()), Err(Failure::Invalid));
    let path = staged(&install);
    fs::write(&path, b"changed").unwrap();
    assert_eq!(install.0.as_ref().unwrap().restart(&path, probe), Err(Failure::Invalid));
    assert!(f.exe.with_extension("relaunched").is_file());
    assert_eq!(fs::read(&f.exe).unwrap(), OLD);
    assert!(!f.root().join(PENDING).exists());
}

#[test]
fn recovers_both_sides_of_publication_and_retains_confirmed_binary() {
    let f = Fixture::new();
    let (ticket, path) = f.tx();
    fs::hard_link(&f.exe, ticket.backup(f.root())).unwrap();
    drop(f.open());
    assert!(!path.exists());
    assert!(!ticket.backup(f.root()).exists());
    let ticket = f.interrupt();
    let mut released = false;
    let recovery = Installation::at(f.exe.clone(), None, probe, || {
        assert!(!f.exe.with_extension("relaunched").exists());
        released = true;
    });
    assert!(matches!(recovery, Err(Failure::Restart)));
    assert!(released);
    assert_eq!(fs::read(&f.exe).unwrap(), OLD);
    assert!(f.exe.with_extension("relaunched").is_file());
    assert!(!ticket.backup(f.root()).exists());
    let ticket = f.interrupt();
    let child = Installation::at(f.exe.clone(), Some(ticket.id), probe, || {}).unwrap();
    child.confirm();
    drop(child);
    drop(f.open());
    assert_eq!(fs::read(&f.exe).unwrap(), NEW);
    assert!(!ticket.backup(f.root()).exists());
    assert!(!f.root().join(CONFIRMED).exists());
}

#[test]
fn a_change_during_publication_restores_the_original_immediately() {
    let f = Fixture::new();
    let local = f.open().0.unwrap();
    let (ticket, path) = f.tx();
    let original = identity(&regular(&path).unwrap()).unwrap();
    fs::write(&path, b"replaced").unwrap();
    assert_eq!(local.replace(&path, original, ticket), Err(Failure::Invalid));
    assert_eq!(fs::read(&f.exe).unwrap(), OLD);
    assert!(!local.restore(ticket).unwrap());
    assert!(!f.root().join(PENDING).exists());
}

#[test]
fn an_interrupted_cleanup_keeps_the_acknowledged_version() {
    let f = Fixture::new();
    let ticket = f.interrupt();
    fs::rename(f.root().join(PENDING), f.root().join(CONFIRMED)).unwrap();
    drop(f.open());
    assert_eq!(fs::read(&f.exe).unwrap(), NEW);
    assert!(!ticket.backup(f.root()).exists());
    assert!(!f.root().join(CONFIRMED).exists());
}

#[test]
fn corrupt_record_or_replaced_backup_never_overwrites_current_exe() {
    let f = Fixture::new();
    let ticket = f.interrupt();
    fs::write(ticket.backup(f.root()), b"unexpected").unwrap();
    assert!(matches!(Installation::at(f.exe.clone(), None, probe, || {}), Err(Failure::Invalid)));
    fs::write(f.root().join(PENDING), b"{}").unwrap();
    assert!(matches!(Installation::at(f.exe.clone(), None, probe, || {}), Err(Failure::Invalid)));
    assert_eq!(fs::read(&f.exe).unwrap(), NEW);
    assert!(!f.exe.with_extension("relaunched").exists());
    assert!(ticket.backup(f.root()).exists());
}

#[test]
fn a_build_placed_by_hand_over_an_unfinished_update_is_kept_and_can_be_settled() {
    for confirmed in [false, true] {
        let f = Fixture::new();
        let ticket = f.interrupt();
        if confirmed {
            fs::rename(f.root().join(PENDING), f.root().join(CONFIRMED)).unwrap();
        }
        fs::write(&f.exe, b"placed by hand").unwrap();
        let leftover = f.open().0.unwrap().staged(ticket.id);
        fs::write(&leftover, NEW).unwrap();
        private(&leftover);
        let mut install = f.open();
        let second = f.open();
        assert_eq!(install.obstacle(), Some(Obstacle::Replaced(f.exe.to_string_lossy().into_owned())));
        assert!(!install.managed());
        assert!(install.candidate().is_err());
        install.sweep();
        assert!(ticket.backup(f.root()).exists());
        assert_eq!(install.settle(), Ok(()));
        assert_eq!(install.obstacle(), None);
        assert_eq!(fs::read(&f.exe).unwrap(), b"placed by hand");
        for path in [ticket.backup(f.root()), leftover, f.root().join(PENDING), f.root().join(CONFIRMED)] {
            assert!(!path.exists(), "{path:?}");
        }
        assert!(!f.exe.with_extension("relaunched").exists());
        drop(second);
        staged(&install);
        drop(install);
        assert_eq!(f.open().obstacle(), None);
    }
}

#[test]
fn settling_keeps_a_backup_that_does_not_match_the_journal() {
    let f = Fixture::new();
    let ticket = f.interrupt();
    fs::write(&f.exe, b"placed by hand").unwrap();
    fs::write(ticket.backup(f.root()), b"unexpected").unwrap();
    let mut install = f.open();
    assert_eq!(install.settle(), Ok(()));
    assert_eq!(fs::read(ticket.backup(f.root())).unwrap(), b"unexpected");
    assert!(!f.root().join(PENDING).exists());
}

#[test]
fn abandoned_downloads_are_removed_only_without_other_instances() {
    let f = Fixture::new();
    let abandoned = f.open().0.unwrap().staged(7);
    let other = f.root().join(format!(".syntra-{:032x}.previous", 7));
    let foreign = [format!(".syntra-7{CANDIDATE}"), format!(".syntra-{}{CANDIDATE}", "G".repeat(32)), format!("syntra-{:032x}{CANDIDATE}", 7)].map(|name| f.root().join(name));
    for path in foreign.iter().chain([&abandoned, &other]) {
        fs::write(path, NEW).unwrap();
    }
    let folder = f.root().join(format!(".syntra-{:032x}{CANDIDATE}", 8));
    fs::create_dir(&folder).unwrap();
    let install = f.open();
    let second = f.open();
    install.sweep();
    assert!(abandoned.exists());
    drop(second);
    install.sweep();
    assert!(!abandoned.exists());
    assert!(foreign.iter().chain([&other, &folder]).all(|path| path.exists()));
    let second = f.open();
    assert_eq!(install.candidate(), Err(Failure::Busy));
    drop(second);
    let path = staged(&install);
    drop(install);
    assert!(path.exists());
    f.open().sweep();
    assert!(!path.exists());
}

#[test]
fn an_unclean_shutdown_reopens_the_current_version_with_the_reason() {
    use crate::update::{hand_over, Candidate};
    for reason in [Failure::Save, Failure::Processes, Failure::Output] {
        let f = Fixture::new();
        let install = f.open();
        let path = staged(&install);
        assert_eq!(hand_over(&install, Candidate(path.clone()), Err(reason)), Err(reason));
        assert_eq!(fs::read(&f.exe).unwrap(), OLD);
        assert_eq!(fs::read_to_string(f.exe.with_extension("relaunched")).unwrap(), format!("{reason:?}"));
        assert!(!path.exists());
        assert!(!f.root().join(PENDING).exists());
    }
}

#[test]
fn an_unclean_shutdown_never_starts_a_build_placed_after_the_download() {
    use crate::update::{hand_over, Candidate};
    let f = Fixture::new();
    let install = f.open();
    let path = staged(&install);
    fs::rename(&f.exe, f.dir.join("moved")).unwrap();
    fs::write(&f.exe, OLD).unwrap();
    private(&f.exe);
    assert_eq!(hand_over(&install, Candidate(path.clone()), Err(Failure::Save)), Err(Failure::Save));
    assert!(!f.exe.with_extension("relaunched").exists());
    assert!(!path.exists());
}

#[test]
fn every_reason_survives_the_restart_environment() {
    for reason in [Failure::Restart, Failure::Save, Failure::Processes, Failure::Output, Failure::Invalid, Failure::Io, Failure::Busy] {
        let names: Vec<_> = REASONS.iter().filter(|(_, failure)| *failure == reason).collect();
        assert_eq!(names.len(), 1, "{reason:?}");
    }
}

#[cfg(unix)]
#[test]
fn unsafe_permissions_are_reported_separately_from_packages() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    let mode = |path: &Path, mode| fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    let shown = |path: &Path| Some(Obstacle::Permissions(path.to_string_lossy().into_owned()));
    let special = Some(Obstacle::SpecialBits(f.root().to_string_lossy().into_owned()));
    for (bits, obstacle) in [(0o755, None), (0o775, shown(f.root())), (0o757, shown(f.root())), (0o2775, shown(f.root())), (0o2755, special)] {
        mode(f.root(), bits);
        assert_eq!(files::updatable(&f.exe, None), if obstacle.is_none() { Ok(()) } else { Err(obstacle.clone()) });
        assert_eq!(f.open().managed(), obstacle.is_some());
        assert_eq!(f.open().obstacle(), obstacle);
    }
    mode(f.root(), 0o775);
    let marker = f.root().join(".syntra-managed");
    fs::write(&marker, []).unwrap();
    assert!(f.open().managed() && f.open().obstacle().is_none());
    fs::remove_file(marker).unwrap();
    mode(f.root(), 0o755);
    mode(&f.exe, 0o775);
    assert_eq!(files::updatable(&f.exe, None), Err(shown(&f.exe)));
    mode(&f.exe, 0o755);
    fs::remove_dir_all(f.dir.join("scripts")).unwrap();
    assert_eq!(files::updatable(&f.exe, None), Err(None));
}

#[cfg(unix)]
#[test]
fn a_linked_home_under_var_is_a_personal_installation() {
    let f = Fixture::new();
    let name = f.dir.file_name().unwrap();
    let real = Path::new("/var/tmp").canonicalize().unwrap().join(name);
    fs::create_dir(&real).unwrap();
    let home = f.dir.join("home");
    std::os::unix::fs::symlink(&real, &home).unwrap();
    let install = |root: &str| {
        let bin = real.join(root).join("bin");
        fs::create_dir_all(&bin).unwrap();
        private(&bin);
        let exe = bin.join("syntra");
        fs::write(&exe, OLD).unwrap();
        private(&exe);
        exe
    };
    let local = install(".local");
    let portable = install("portable");
    for name in ["assets/syntra.desktop", "scripts/install-linux.sh"] {
        let path = real.join("portable").join(name);
        fs::create_dir(path.parent().unwrap()).unwrap();
        fs::write(path, []).unwrap();
    }
    let results = [&local, &portable].map(|exe| [Some(home.clone()), Some(real.clone()), None, Some(f.dir.clone())].map(|home| files::updatable(exe, home)));
    fs::remove_dir_all(&real).unwrap();
    for result in results {
        assert_eq!(result, [Ok(()), Ok(()), Err(None), Err(None)]);
    }
    assert_eq!(files::updatable(Path::new("/var/lib/syntra/bin/syntra"), Some(home)), Err(None));
}

#[test]
fn failed_launch_and_exit_before_first_frame_roll_back() {
    for launch in [refuse_new, probe] {
        let f = Fixture::new();
        let install = f.open();
        let path = staged(&install);
        assert_eq!(install.0.as_ref().unwrap().restart(&path, launch), Err(Failure::Restart));
        assert_eq!(fs::read(&f.exe).unwrap(), OLD);
        assert!(f.exe.with_extension("relaunched").is_file());
        assert!(!f.root().join(PENDING).exists());
    }
}

#[cfg(windows)]
#[test]
fn locked_destination_keeps_the_working_executable() {
    use std::os::windows::fs::OpenOptionsExt;
    let f = Fixture::new();
    let install = f.open();
    let path = staged(&install);
    let _held = File::options().read(true).share_mode(1).open(&f.exe).unwrap();
    let result = install.0.as_ref().unwrap().install(&path, probe);
    assert!(matches!(result, Err(Failure::Busy | Failure::Io)), "{result:?}");
    assert_eq!(fs::read(&f.exe).unwrap(), OLD);
    assert!(!f.root().join(PENDING).exists());
}

fn run_fixture(exe: &Path, id: Result<u128, Failure>) -> Result<Child, Failure> {
    let mut command = Command::new(exe);
    let bin = exe.parent().unwrap();
    command.current_dir(bin).env("PATH", bin).env_remove("GH_TOKEN").env_remove("GITHUB_TOKEN").args(["--exact", PROBE, "--nocapture"]).env("SYNTRA_TEST_REPLACEMENT_CHILD", "1");
    if let Ok(id) = id {
        command.env(TOKEN, format!("{id:032x}"));
    } else {
        command.env_remove(TOKEN);
    }
    command.spawn().map_err(io)
}

#[test]
fn replacement_process() {
    let exe = std::env::current_exe().unwrap().canonicalize().unwrap();
    let fixture = exe.parent().and_then(Path::parent).filter(|dir| dir.parent() == std::env::temp_dir().canonicalize().ok().as_deref()).and_then(Path::file_name).is_some_and(|name| name.to_string_lossy().starts_with("syntra-install-"));
    if std::env::var_os("SYNTRA_TEST_REPLACEMENT_CHILD").is_none() {
        let f = Fixture::new();
        fs::copy(&exe, &f.exe).unwrap();
        private(&f.exe);
        let before = fs::metadata(&f.exe).unwrap().len();
        let mut child = run_fixture(&f.exe, Err(Failure::Restart)).unwrap();
        assert!(child.wait().unwrap().success());
        assert_eq!(fs::metadata(&f.exe).unwrap().len(), before + 3);
        let deadline = Instant::now() + Duration::from_secs(10);
        while f.root().join(CONFIRMED).exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(!f.root().join(PENDING).exists());
        assert!(!f.root().join(CONFIRMED).exists());
        return;
    }
    assert!(fixture);
    assert_eq!(exe.file_stem().unwrap(), "syntra");
    assert_eq!(std::env::split_paths(&std::env::var_os("PATH").unwrap()).collect::<Vec<_>>(), [exe.parent().unwrap()]);
    assert!(!exe.with_file_name(format!("gh{}", std::env::consts::EXE_SUFFIX)).exists());
    let install = Installation::open(|| {}).unwrap();
    if std::env::var_os(TOKEN).is_some() {
        install.confirm();
        return;
    }
    let path = install.candidate().unwrap();
    let pipeline = path.with_extension("pipeline");
    crate::runtime::tests::checkpoint_watcher(&pipeline, || {
        fs::copy(exe, &path).unwrap();
        private(&path);
        {
            let mut output = File::options().append(true).open(&path).unwrap();
            output.write_all(b"new").unwrap();
        }
        let hash = digest(&regular(&path).unwrap()).unwrap();
        install.seal(&path, hash).unwrap();
    });
    install.0.as_ref().unwrap().install(&path, run_fixture).unwrap();
}

#[cfg(windows)]
#[test]
fn seal_does_not_need_a_second_write_lease_after_the_version_probe() {
    use std::os::windows::fs::OpenOptionsExt;
    let f = Fixture::new();
    let install = f.open();
    let path = install.candidate().unwrap();
    let mut output = File::create_new(&path).unwrap();
    output.write_all(NEW).unwrap();
    output.sync_all().unwrap();
    drop(output);
    let held = File::options().read(true).share_mode(1).open(&path).unwrap();
    assert_eq!(File::options().write(true).open(&path).unwrap_err().raw_os_error(), Some(32));
    assert_eq!(install.seal(&path, Sha256::digest(NEW).into()), Ok(()));
    drop(held);
}
