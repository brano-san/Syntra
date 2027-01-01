use super::*;
use syntra_core::event::ProviderKind;
use syntra_core::maintenance::{InstallProgress, ProviderAccess};
#[cfg(windows)]
use syntra_core::maintenance::{Installer, Method};

const KIMI: ProviderKind = ProviderKind::Kimi;

fn fake(folder: &std::path::Path) -> PathBuf {
    let bin = folder.join("bin");
    fs::create_dir(&bin).unwrap();
    let file = bin.join(format!("kimi{}", std::env::consts::EXE_SUFFIX));
    fs::copy(child_path(), &file).unwrap();
    file
}

fn plan(temp: &Temp, args: &[&str]) -> Launch {
    let project = temp.0.join("project");
    fs::create_dir_all(&project).unwrap();
    let path = temp.0.join("bin").to_str().unwrap().to_owned();
    Launch { program: Program::Named("kimi".into()), args: args.iter().map(|arg| (*arg).into()).collect(), cwd: project.to_str().unwrap().into(), env: vec![("PATH".into(), Some(path))] }
}

fn line(rx: &Receiver<HostEvent>, expected: &str) {
    assert!(matches!(next(rx), HostEvent::Line { bytes, .. } if String::from_utf8_lossy(&bytes).trim_end() == expected));
}

#[test]
fn login_lines_arrive_live_from_stderr_and_finish_without_closing_the_browser() {
    let temp = Temp::new("kimi login");
    fake(&temp.0);
    let (host, rx) = start(true);
    for args in [&["login"][..], &["login", "--region", "cn"]] {
        let (watched, accept) = watched_tree();
        let mut plan = plan(&temp, args);
        plan.env.push(("SYNTRA_KIMI_FIXTURE".into(), watched.args.last().cloned()));
        let id = spawned(&host, &rx, plan);
        line(&rx, "Open https://kimi.invalid/device?code=AB12");
        let mut browser = accept();
        assert!(host.write_line(id, b"y".to_vec(), false, None));
        line(&rx, "Signed in");
        loop {
            match next(&rx) {
                HostEvent::Exited { code, stderr_tail, cleanup, .. } => {
                    assert_eq!((code, cleanup), (Some(0), Cleanup::Complete));
                    assert!(String::from_utf8_lossy(&stderr_tail).contains("plain output"));
                    break;
                }
                HostEvent::Line { .. } => panic!("unexpected line"),
                _ => {}
            }
        }
        browser.write_all(b"X").unwrap();
        let mut alive = [0];
        browser.read_exact(&mut alive).unwrap();
        assert_eq!(&alive, b"X");
    }
    shutdown(&host, &rx);
}

#[test]
fn cancelling_a_login_stops_its_whole_process_tree() {
    let temp = Temp::new("kimi cancel");
    fake(&temp.0);
    let (host, rx) = start(true);
    let (watched, accept) = watched_tree();
    let mut plan = plan(&temp, &["login"]);
    plan.env.push(("SYNTRA_KIMI_FIXTURE".into(), watched.args.last().cloned()));
    let id = spawned(&host, &rx, plan);
    let browser = accept();
    assert!(host.send(ToHost::Kill { process: id, grace_ms: 200 }));
    while !matches!(next(&rx), HostEvent::Exited { cleanup: Cleanup::Complete, .. }) {}
    disconnected(browser);
    shutdown(&host, &rx);
}

#[test]
fn a_python_kimi_found_by_its_version_is_reported_by_name_and_missing_lists_install_tools() {
    let temp = Temp::new("kimi legacy");
    let (host, rx) = start(true);
    host.spawn(plan(&temp, &["acp"]));
    let HostEvent::SpawnFailed { error, .. } = rx.recv_timeout(WAIT).unwrap() else { panic!() };
    assert!(matches!(error.kind, HostErrorKind::CliMissing(_)), "{error:?}");
    fake(&temp.0);
    for (version, message) in [("kimi, version 1.52.0", "kimi legacy"), ("something else", "kimi incompatible")] {
        fs::write(temp.0.join("bin/kimi-version"), version).unwrap();
        let error = reply(&rx, host.request(Request::Resolve { launch: plan(&temp, &["acp"]) })).unwrap_err();
        assert_eq!((error.kind, error.message.as_str()), (HostErrorKind::Unsupported, message));
    }
    shutdown(&host, &rx);
}

struct Hostd {
    child: std::process::Child,
    writer: std::process::ChildStdin,
    reader: std::process::ChildStdout,
    next: u64,
}

impl Hostd {
    fn start(configure: impl FnOnce(&mut Command)) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_syntra-hostd"));
        command.arg("serve").env("SYNTRA_ISOLATED_DISCOVERY", "1").env_remove("SYNTRA_PATH_ONLY").stdin(Stdio::piped()).stdout(Stdio::piped());
        configure(&mut command);
        let mut child = command.spawn().unwrap();
        let mut writer = child.stdin.take().unwrap();
        let mut reader = child.stdout.take().unwrap();
        frame::handshake_client(&mut reader, &mut writer).unwrap();
        let welcome = frame::read_frame(&mut reader, &mut Vec::new()).unwrap();
        assert!(matches!(welcome, FromHost::Welcome { .. }));
        Self { child, writer, reader, next: 0 }
    }

    fn request(&mut self, request: Request) -> (Result<Reply, HostError>, Vec<InstallProgress>) {
        self.next += 1;
        let id = RequestId(self.next);
        frame::write_frame(&mut self.writer, &ToHost::Request { id, request }, &mut Vec::new()).unwrap();
        let mut events = Vec::new();
        loop {
            match frame::read_frame(&mut self.reader, &mut Vec::new()).unwrap() {
                FromHost::Reply { result: Ok(Reply::InstallProgress(event)), .. } => events.push(event),
                FromHost::Reply { id: received, result } if received == id => return (result, events),
                _ => panic!("unexpected frame"),
            }
        }
    }

    fn finish(mut self) {
        frame::write_frame(&mut self.writer, &ToHost::Goodbye { grace_ms: 100 }, &mut Vec::new()).unwrap();
        assert!(matches!(frame::read_frame(&mut self.reader, &mut Vec::new()).unwrap(), FromHost::Drained { .. }));
        assert!(self.child.wait().unwrap().success());
    }
}

#[test]
fn home_access_and_logout_use_the_environment_of_the_host() {
    let temp = Temp::new("kimi account");
    let file = fake(&temp.0);
    let absolute = temp.0.join("profile").to_str().unwrap().to_owned();
    let long = temp.0.join("x".repeat(4096)).to_str().unwrap().to_owned();
    for (value, expected) in [(Some(absolute.as_str()), Some(absolute.clone())), (None, None), (Some(""), None), (Some("relative/profile"), None), (Some(long.as_str()), None)] {
        let mut host = Hostd::start(|command| {
            command.env_remove("KIMI_CODE_HOME");
            if let Some(value) = value {
                command.env("KIMI_CODE_HOME", value);
            }
        });
        assert_eq!(host.request(Request::ProviderHome { provider: KIMI }).0.unwrap(), Reply::ProviderHome(expected));
        assert_eq!(host.request(Request::ProviderHome { provider: ProviderKind::Codex }).0.unwrap_err().kind, HostErrorKind::Unsupported);
        host.finish();
    }
    let mut host = Hostd::start(|command| {
        command.env_remove("SYNTRA_ISOLATED_DISCOVERY").env("SYNTRA_KIMI_PATH", &file).env("KIMI_CODE_BASE_URL", "https://private.invalid").env("KIMI_MODEL_NAME", "alone");
    });
    let mut launch = plan(&temp, &["acp"]);
    let access = |host: &mut Hostd, launch: &Launch, provider| host.request(Request::ProviderAccess { launch: launch.clone(), provider }).0;
    let expected = |overrides: &[&str]| Reply::ProviderAccess(ProviderAccess { subscription: true, others: vec!["local".into()], overrides: overrides.iter().map(|name| (*name).into()).collect() });
    assert_eq!(access(&mut host, &launch, KIMI).unwrap(), expected(&["KIMI_CODE_BASE_URL"]));
    launch.env.extend([("KIMI_CODE_BASE_URL".into(), None), ("KIMI_MODEL_API_KEY".into(), Some("secret-value".into()))]);
    let reply = access(&mut host, &launch, KIMI).unwrap();
    assert_eq!(reply, expected(&["KIMI_MODEL_NAME"]));
    assert!(!format!("{reply:?}").contains("secret-value"));
    assert_eq!(access(&mut host, &launch, ProviderKind::Codex).unwrap_err().kind, HostErrorKind::Unsupported);
    assert!(!temp.0.join("bin/signed-out").exists());
    let logout = Request::ProviderLogout { launch: launch.clone(), provider: KIMI };
    assert_eq!(host.request(logout).0.unwrap(), Reply::Text { text: "".into(), truncated: false });
    assert!(temp.0.join("bin/signed-out").exists());
    host.finish();
}

#[test]
fn cancelling_a_silent_logout_ends_it_without_success() {
    let temp = Temp::new("kimi silent");
    let file = fake(&temp.0);
    let (watched, accept) = watched_tree();
    let mut host = Hostd::start(|command| {
        command.env_remove("SYNTRA_ISOLATED_DISCOVERY").env("SYNTRA_KIMI_PATH", &file).env("SYNTRA_KIMI_FIXTURE", watched.args.last().unwrap());
    });
    let id = RequestId(90);
    let request = Request::ProviderLogout { launch: plan(&temp, &["acp"]), provider: KIMI };
    frame::write_frame(&mut host.writer, &ToHost::Request { id, request }, &mut Vec::new()).unwrap();
    let worker = accept();
    frame::write_frame(&mut host.writer, &ToHost::Cancel { id }, &mut Vec::new()).unwrap();
    let FromHost::Reply { result, .. } = frame::read_frame(&mut host.reader, &mut Vec::new()).unwrap() else { panic!() };
    assert_eq!(result.unwrap_err().kind, HostErrorKind::Cancelled);
    disconnected(worker);
    host.finish();
}

#[test]
#[ignore = "requires SYNTRA_KIMI_TEST_CLI, an isolated Kimi Code launcher, and Node.js on PATH"]
fn real_cli_lists_providers_and_signs_out_in_a_disposable_profile() {
    let cli = std::env::var("SYNTRA_KIMI_TEST_CLI").unwrap();
    let temp = Temp::new("kimi real");
    let mut host = Hostd::start(|command| {
        command.env_remove("SYNTRA_ISOLATED_DISCOVERY").env("SYNTRA_KIMI_PATH", &cli).env("KIMI_CODE_HOME", temp.0.join("profile")).env("HOME", &temp.0).env("USERPROFILE", &temp.0);
    });
    let launch = Launch { program: Program::Named("kimi".into()), args: vec![], cwd: temp.0.to_str().unwrap().into(), env: vec![] };
    let Reply::Maintenance(report) = host.request(Request::CliVersion { launch: launch.clone(), provider: KIMI }).0.unwrap() else { panic!() };
    assert!(report.installed.is_some_and(|version| !KIMI.cli_below_minimum(&version)));
    assert_eq!(host.request(Request::ProviderAccess { launch, provider: KIMI }).0.unwrap(), Reply::ProviderAccess(ProviderAccess::default()));
    let logout = Request::ProviderLogout { launch: Launch { program: Program::Named("kimi".into()), args: vec![], cwd: temp.0.to_str().unwrap().into(), env: vec![] }, provider: KIMI };
    assert!(matches!(host.request(logout).0.unwrap(), Reply::Text { .. }));
    host.finish();
}

#[cfg(windows)]
#[test]
#[ignore = "reads the public release version and updates only fake programs"]
fn updates_use_the_original_manager_and_require_the_new_version() {
    use syntra_core::maintenance::Issue;
    for winget in [false, true] {
        let temp = Temp::new("kimi update");
        let apps = temp.0.join("Microsoft/WindowsApps");
        let folder = if winget { temp.0.join("Microsoft/WinGet/Packages/MoonshotAI.KimiCodeCLI_Microsoft.Winget.Source_8wekyb3d8bbwe") } else { temp.0.join(".kimi-code/bin") };
        for dir in [&apps, &folder] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::copy(child_path(), apps.join("winget.exe")).unwrap();
        fs::copy(child_path(), folder.join("kimi.exe")).unwrap();
        fs::write(folder.join("kimi-version"), "2.11.1").unwrap();
        let mut host = Hostd::start(|command| {
            command.envs([("PATH", &temp.0), ("USERPROFILE", &temp.0), ("LOCALAPPDATA", &temp.0), ("APPDATA", &temp.0)]);
        });
        let launch = Launch { program: Program::Named("kimi".into()), args: vec![], cwd: temp.0.to_str().unwrap().into(), env: vec![] };
        let mut run = |install| {
            let Reply::Maintenance(report) = host.request(Request::Maintenance { launch: launch.clone(), provider: KIMI, install }).0.unwrap() else { panic!() };
            report
        };
        let offered = run(None);
        let ticket = Box::new(offered.ticket.unwrap());
        assert_eq!((ticket.method, ticket.installed.as_str()), (Method::Native, "2.11.1"));
        if !winget {
            assert_eq!(run(Some(ticket.clone())).issue, Some(Issue::Verification));
            fs::write(folder.join("kimi-next"), &ticket.latest).unwrap();
        }
        let updated = run(Some(ticket.clone()));
        assert_eq!((updated.issue, updated.installed), (None, Some(ticket.latest.clone())));
        host.finish();
    }
}

#[cfg(windows)]
#[test]
fn winget_installs_kimi_with_progress_and_the_result_is_verified() {
    let temp = Temp::new("kimi winget");
    let apps = temp.0.join("Microsoft/WindowsApps");
    fs::create_dir_all(&apps).unwrap();
    fs::copy(child_path(), apps.join("winget.exe")).unwrap();
    let mut host = Hostd::start(|command| {
        command.envs([("PATH", &temp.0), ("USERPROFILE", &temp.0), ("LOCALAPPDATA", &temp.0), ("APPDATA", &temp.0)]);
    });
    let Reply::Inventory(inventory) = host.request(Request::InspectInstall(KIMI)).0.unwrap() else { panic!() };
    let preview = |wanted| inventory.commands.iter().find(|(installer, _)| *installer == wanted).map(|(_, text)| text.clone());
    assert!(preview(Installer::Official).unwrap().ends_with("'irm https://code.kimi.com/kimi-code/install.ps1 | iex'"));
    let install = |preview| Request::ReviewedInstall { provider: KIMI, installer: Installer::WinGet, preview };
    assert!(matches!(host.request(install("other".into())).0.unwrap(), Reply::InstallFailed(syntra_core::maintenance::InstallError::Changed)));
    let (result, events) = host.request(install(preview(Installer::WinGet).unwrap()));
    assert_eq!(events, [InstallProgress::Started, InstallProgress::Downloading, InstallProgress::Installed, InstallProgress::Exit(Some(0))]);
    let Reply::Maintenance(report) = result.unwrap() else { panic!() };
    assert_eq!((report.installed.as_deref(), report.method), (Some("2.12.0"), Method::Native));
    assert!(report.executable.contains("MoonshotAI.KimiCodeCLI"));
    assert_eq!(host.request(install("other".into())).0.unwrap_err().kind, HostErrorKind::AlreadyExists);
    host.finish();
}
