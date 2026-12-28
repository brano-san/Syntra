use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

include!(concat!(env!("OUT_DIR"), "/helper.rs"));
const WRAPPER: &str = include_str!("wsl-host.sh");

fn linux(distro: &str, script: &str, args: &[&str], stdin: Option<std::fs::File>) -> io::Result<String> {
    let mut command = Command::new(r"C:\Windows\System32\wsl.exe");
    command.args(["-d", distro, "--exec", "/usr/bin/python3", "-I", "-B", "-c", script]).args(args);
    if let Some(input) = stdin {
        command.stdin(input);
    }
    let output = command.output()?;
    if !output.status.success() {
        return Err(io::Error::other(String::from_utf8_lossy(&output.stderr).into_owned()));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

pub struct Project {
    pub distro: String,
    pub path: PathBuf,
    folder: String,
    root: String,
    inode: String,
    restore: Option<(Vec<u8>, String)>,
}

impl Project {
    pub fn new(name: &str, setup: &str) -> Self {
        assert!(LINUX_HELPER == Some(WRAPPER.as_bytes()), "build these tests with SYNTRA_HOSTD set to the absolute path of tests/stage/wsl-host.sh in a private CARGO_TARGET_DIR");
        assert!(!name.is_empty() && name.chars().all(|c| c.is_alphanumeric()));
        let distro = std::env::var("SYNTRA_WSL").unwrap();
        let fakes = std::env::var("SYNTRA_WSL_FAKES").expect("set SYNTRA_WSL_FAKES to the Linux directory containing the two Syntra fakes");
        let helper = Path::new(env!("CARGO_BIN_EXE_syntra")).ancestors().nth(2).unwrap().join("x86_64-unknown-linux-musl/helper/syntra-hostd");
        let input = std::fs::File::open(&helper).expect("build syntra-hostd --target x86_64-unknown-linux-musl --profile helper first");
        let identity = linux(&distro, CREATE, &[], None).expect("create a private WSL directory");
        let (root, inode) = identity.split_once(' ').unwrap();
        let folder = format!("{root}/{name}");
        let path = PathBuf::from(format!(r"\\wsl.localhost\{distro}{}", folder.replace('/', "\\")));
        let mut project = Self { distro, path, folder, root: root.into(), inode: inode.into(), restore: None };
        // SAFETY: Each integration binary runs one test and prepares its environment before starting the shell.
        unsafe {
            std::env::set_var("WSLENV", "SYNTRA_STAGE_HOME/u");
            std::env::set_var("SYNTRA_STAGE_HOME", root);
        }
        let script = format!("{PREPARE}\n{setup}");
        let digest = linux(&project.distro, &script, &[&project.folder, &fakes, WRAPPER], Some(input)).expect("prepare the private WSL host and verify both Syntra fakes");
        project.restore = Some((std::fs::read(helper).unwrap(), digest));
        project
    }

    pub fn processes(&self, both_providers: bool) -> String {
        linux(&self.distro, PROCESSES, &[&self.folder, if both_providers { "both" } else { "observe" }], None).expect("identify the test host and its fake providers")
    }

    #[allow(dead_code)]
    pub fn stop_test_host(&self) -> String {
        linux(&self.distro, PROCESSES, &[&self.folder, "stop"], None).expect("stop only the host of this project's fake provider")
    }

    pub fn check_exit(&self, processes: &str) {
        linux(&self.distro, WAIT, &[processes], None).expect("the WSL test processes must exit");
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let removed = linux(&self.distro, CLEANUP, &[&self.root, &self.inode], None);
        if let Some((bytes, digest)) = self.restore.take() {
            if let Err(e) = syntra_host::wsl::install(&self.distro, &bytes, &digest) {
                eprintln!("restore standard WSL helper: {e:?}");
                assert!(std::thread::panicking());
            }
        }
        if let Err(e) = removed {
            eprintln!("cleanup {}: {e}", self.root);
            assert!(std::thread::panicking());
        }
    }
}

const CREATE: &str = r#"
import pathlib, tempfile
root = pathlib.Path(tempfile.mkdtemp(dir="/tmp", prefix="syntra-stage-"))
print(root, root.stat().st_ino)
"#;

const PREPARE: &str = r#"
import hashlib, json, os, pathlib, pwd, shutil, subprocess, sys
folder, source, wrapper = sys.argv[1:]
home = pathlib.Path(folder).parent
assert str(home) == os.environ["SYNTRA_STAGE_HOME"] and home.stat().st_uid == os.getuid()
source = pathlib.Path(source)
assert source.is_absolute() and not source.resolve().is_relative_to(pathlib.Path.home() / ".local/bin")
local = home / ".local/bin"
local.mkdir(parents=True)
helper = home / "syntra-hostd"
data = sys.stdin.buffer.read()
assert data.startswith(b"\x7fELF")
helper.write_bytes(data)
helper.chmod(0o700)
print(hashlib.sha256(data).hexdigest())
os.environ.update(HOME=str(home), PATH=f"{local}:/usr/bin:/bin")
shell = pwd.getpwuid(os.getuid()).pw_shell
login = subprocess.check_output([shell, "-lc", 'printf "\n%s\n" "$PATH"'], cwd=home, timeout=2, text=True).splitlines()[-1]
for name in ("claude", "codex"):
    fake = local / name
    original = source / name
    assert original.is_file() and not original.is_symlink()
    data = original.read_bytes()
    assert data.startswith(b"\x7fELF") and b"syntra-lab/src/fake/" in data, f"not a Syntra fake: {name}"
    fake.write_bytes(data)
    fake.chmod(0o700)
    for path in (login, os.environ["PATH"]):
        if str(local) not in path.split(":"):
            path = str(local) + ":" + path
        assert fake.samefile(shutil.which(name, path=path)), f"unexpected {name} on PATH"
probe = subprocess.check_output(["/bin/sh", "-c", wrapper, "wsl-host.sh", "probe"], cwd=home, timeout=3)
assert json.loads(probe)["home"] == str(home)
os.mkdir(folder)
os.chdir(folder)
"#;

const PROCESSES: &str = r#"
import os, signal, sys
from pathlib import Path
folder, action = sys.argv[1:]
home = Path(folder).parent
fakes = {(home / ".local/bin" / name).resolve() for name in ("claude", "codex")}
def matches(p):
    try:
        if (p / "exe").readlink() not in fakes:
            return False
        if action == "observe":
            return (parent(parent(p)) / "exe").readlink() == home / "syntra-hostd"
        return os.readlink(p / "cwd") == folder
    except OSError:
        return False
def parent(p):
    return Path("/proc") / next(line.split()[1] for line in (p / "status").read_text().splitlines() if line.startswith("PPid:"))
def args(p):
    return (p / "cmdline").read_bytes().rstrip(b"\0").split(b"\0")
def children(p):
    for task in (p / "task").glob("*/children"):
        try:
            for pid in task.read_text().split():
                yield Path("/proc") / pid
        except FileNotFoundError:
            continue
anchors = [p for p in Path("/proc").glob("[0-9]*") if matches(p)]
assert anchors, "no fake running in the test project"
host, = {parent(parent(p)) for p in anchors}
fd = os.pidfd_open(int(host.name))
exe = (host / "exe").readlink()
assert exe == home / "syntra-hostd"
assert args(host) == [bytes(exe), b"serve"]
owned = {host}
providers = set()
for reaper in children(host):
    try:
        if not (reaper / "exe").samefile(host / "exe") or args(reaper)[1:2] != [b"reap"]:
            continue
        for provider in children(reaper):
            if (provider / "exe").readlink() in fakes:
                owned.update((provider, reaper))
                providers.add((provider / "exe").readlink())
    except FileNotFoundError:
        continue
assert set(anchors) <= owned
if action == "both":
    assert providers == fakes, "both providers must run under the test host"
print(" ".join(f"{p.name}:{p.stat().st_ino}" for p in owned))
if action == "stop":
    provider, = anchors
    assert matches(provider) and parent(parent(provider)) == host
    signal.pidfd_send_signal(fd, signal.SIGKILL)
os.close(fd)
"#;

const WAIT: &str = r#"
import os, sys, time
def running(identity):
    pid, inode = identity.split(":")
    try:
        return os.stat(f"/proc/{pid}").st_ino == int(inode) and os.path.islink(f"/proc/{pid}/exe")
    except FileNotFoundError:
        return False
for _ in range(50):
    alive = [identity for identity in sys.argv[1].split() if running(identity)]
    if not alive:
        break
    time.sleep(0.1)
assert not alive, f"test processes still running: {alive}"
"#;

const CLEANUP: &str = r#"
import os, shutil, sys
from pathlib import Path
root = Path(sys.argv[1])
assert root.parent == Path("/tmp") and root.name.startswith("syntra-stage-")
assert not root.is_symlink() and root.stat().st_uid == os.getuid() and root.stat().st_ino == int(sys.argv[2])
shutil.rmtree(root)
"#;
