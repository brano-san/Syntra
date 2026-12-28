use super::*;
use syntra_core::command::Utility;
use syntra_core::event::ProviderKind;

fn invalid(reason: &'static str) -> HostError {
    HostError::new(HostErrorKind::Unsupported, reason)
}

fn safe_name(value: &str) -> bool {
    !value.is_empty() && value.len() <= 128 && value.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.')) && !value.starts_with(['.', '-']) && !value.ends_with('.')
}

fn prompt(home: &Path, name: &str) -> Result<String, HostError> {
    let base = std::env::var_os("CODEX_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".codex"));
    if !base.is_absolute() {
        return Err(invalid("invalid home folder"));
    }
    let dir = base.join("prompts");
    if name.is_empty() {
        if !dir.symlink_metadata()?.file_type().is_dir() {
            return Err(invalid("invalid prompt path"));
        }
        let mut names = Vec::new();
        for entry in fs::read_dir(&dir)?.take(1024) {
            let entry = entry?;
            if !entry.file_type()?.is_file() {
                continue;
            }
            let path = entry.path();
            if path.extension().and_then(|v| v.to_str()) != Some("md") {
                continue;
            }
            if let Some(stem) = path.file_stem().and_then(|v| v.to_str()).filter(|s| safe_name(s)) {
                names.push(stem.to_owned());
            }
        }
        names.sort();
        names.truncate(128);
        return Ok(names.join("\n"));
    }
    if !safe_name(name) {
        return Err(invalid("invalid utility name"));
    }
    let file = dir.join(format!("{name}.md"));
    if !dir.symlink_metadata()?.file_type().is_dir() || !file.symlink_metadata()?.file_type().is_file() {
        return Err(invalid("invalid prompt path"));
    }
    if file.metadata()?.len() > 32768 {
        return Err(invalid("invalid prompt text"));
    }
    let mut content = String::new();
    File::open(file)?.take(32769).read_to_string(&mut content)?;
    if content.len() > 32768 || content.contains('\0') {
        return Err(invalid("invalid prompt text"));
    }
    Ok(content)
}

fn worktree(cwd: &str, name: &str, stop: &AtomicBool) -> Result<String, HostError> {
    if !safe_name(name) {
        return Err(invalid("invalid utility name"));
    }
    let (root, cut) = git(cwd, vec!["rev-parse", "--show-toplevel"], 8192, stop)?;
    let root = std::str::from_utf8(&root).map_err(|_| invalid("non-Unicode path"))?.trim_end_matches(['\n', '\r']);
    if cut || !Path::new(root).is_absolute() || root.contains(['\n', '\r']) {
        return Err(invalid("Git worktree unavailable"));
    }
    let base = Path::new(root);
    let stem = base.file_name().and_then(|n| n.to_str()).ok_or_else(|| invalid("non-Unicode path"))?;
    let path = base.with_file_name(format!("{stem}-{name}"));
    if path.try_exists()? || path.symlink_metadata().is_ok() {
        return Err(HostError::new(HostErrorKind::AlreadyExists, "destination exists"));
    }
    let directory = path.to_str().ok_or_else(|| invalid("non-Unicode path"))?;
    git(root, vec!["worktree", "add", "--detach", "--", directory, "HEAD"], 65536, stop)?;
    Ok(if cfg!(windows) { directory.replace('/', "\\") } else { directory.into() })
}

fn save(home: &Path, provider: ProviderKind, description: &str) -> Result<String, HostError> {
    if description.trim().is_empty() || description.len() > 8192 {
        return Err(invalid("invalid report text"));
    }
    let stamp = std::time::SystemTime::now().duration_since(UNIX_EPOCH).map_err(|_| invalid("invalid system time"))?.as_nanos();
    let file = home.join(format!("Syntra-feedback-{stamp}.md"));
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut output = options.open(&file)?;
    writeln!(output, "# Syntra {} · {} · {}\n\n{}", env!("CARGO_PKG_VERSION"), provider.label(), std::env::consts::OS, description)?;
    output.sync_all()?;
    Ok(file.to_string_lossy().into_owned())
}

fn run(cwd: &str, program: &str, args: &[&str], input: Option<Vec<u8>>, stop: &AtomicBool) -> Result<String, HostError> {
    let mut launch = Launch { program: Program::Named(program.into()), cwd: cwd.into(), args: args.iter().map(|s| s.to_string()).collect(), env: Vec::new() };
    let exe = resolve::prepare(&mut launch)?;
    let timeout = if input.is_some() { 600 } else { 25 };
    let (bytes, cut) = process::capture_with_input(&exe, &launch, 1 << 20, Duration::from_secs(timeout), stop, input)?;
    if cut {
        return Err(invalid("utility output too large"));
    }
    String::from_utf8(bytes).map_err(|_| invalid("invalid input data"))
}

fn cloud_answer(stream: &str) -> Result<String, HostError> {
    let mut answer = None;
    let mut done = false;
    for line in stream.lines().filter(|l| !l.trim().is_empty()) {
        let v: serde_json::Value = serde_json::from_str(line).map_err(|_| invalid("cloud response invalid"))?;
        match v["type"].as_str() {
            Some("turn.completed") => done = true,
            Some("turn.failed") => return Err(invalid("cloud run failed")),
            Some("item.completed") if v["item"]["type"] == "agent_message" => answer = v["item"]["text"].as_str().map(str::to_owned),
            _ => {}
        }
    }
    answer.filter(|s| done && !s.trim().is_empty() && s.len() <= 65536).ok_or_else(|| invalid("cloud response invalid"))
}

pub(super) fn execute(cwd: &str, operation: Utility, stop: &AtomicBool) -> Result<Reply, HostError> {
    let home = resolve::facts().home;
    let cwd = if cwd.is_empty() { home.as_str() } else { cwd };
    if !Path::new(&home).is_absolute() || !Path::new(cwd).is_absolute() {
        return Err(invalid("invalid home folder"));
    }
    let text = match operation {
        Utility::Prompt(name) => prompt(Path::new(&home), &name)?,
        Utility::Worktree(name) => worktree(cwd, &name, stop)?,
        Utility::Report { provider, description } => save(Path::new(&home), provider, &description)?,
        Utility::Logout(provider) => {
            match provider {
                ProviderKind::Acp(_) => return Err(invalid("unsupported logout")),
                ProviderKind::Codex => run(&home, "codex", &["logout"], None, stop)?,
                ProviderKind::Claude => run(&home, "claude", &["auth", "logout"], None, stop)?,
            };
            String::new()
        }
        Utility::Daemon(action) => {
            if !matches!(action.as_str(), "version" | "start" | "stop" | "restart") {
                return Err(invalid("invalid daemon command"));
            }
            let result = run(&home, "codex", &["app-server", "daemon", &action], None, stop)?;
            if action == "version" && result.len() <= 4096 {
                result
            } else {
                String::new()
            }
        }
        Utility::Cloud { environment, prompt } => {
            if prompt.trim().is_empty() || prompt.len() > 16384 || (!environment.is_empty() && !safe_name(&environment)) {
                return Err(invalid("invalid cloud request"));
            }
            let mut args = vec!["exec", "--cloud", "--json"];
            if !environment.is_empty() {
                args.extend(["--env", &environment])
            }
            args.push("-");
            cloud_answer(&run(cwd, "codex", &args, Some(prompt.into_bytes()), stop)?)?
        }
    };
    Ok(Reply::Text { text: text.into(), truncated: false })
}

#[cfg(test)]
mod tests;
