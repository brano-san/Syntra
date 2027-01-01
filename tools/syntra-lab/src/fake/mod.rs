mod claude;
mod codex;
mod wire;

use std::{
    io::{self, BufRead, Read, Write},
    time::{Instant, Duration, SystemTime, UNIX_EPOCH},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    process::{Child, Command, Stdio},
};
use serde_json::{json, Value};
use wire::send;

pub enum Provider {
    Claude,
    Codex,
}

pub fn codex_version() -> &'static str {
    if std::env::current_exe().is_ok_and(|path| path.with_file_name(".syntra-lab-old-codex").is_file()) {
        "0.176.0"
    } else {
        "0.177.4"
    }
}

pub fn executable(provider: Provider) -> io::Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    run(provider, &args.iter().map(String::as_str).collect::<Vec<_>>())
}

pub fn run(provider: Provider, args: &[&str]) -> io::Result<()> {
    if matches!(provider, Provider::Codex) {
        match args {
            ["app-server", "daemon", "version"] => return writeln!(io::stdout().lock(), "{}", json!({"daemonVersion":"fixture-1"})),
            ["exec", "--cloud", "--json", "--env", "test-env", "-"] => {
                let mut input = String::new();
                io::stdin().lock().take(16385).read_to_string(&mut input)?;
                if input != "Check fixture" {
                    return Err(io::Error::other("unexpected cloud input"));
                }
                let mut out = io::stdout().lock();
                writeln!(out, "{}", json!({"type":"item.completed","item":{"type":"agent_message","text":"Cloud fixture answer"}}))?;
                return writeln!(out, "{}", json!({"type":"turn.completed"}));
            }
            _ => {}
        }
    }
    if args.contains(&"--version") {
        return writeln!(
            io::stdout().lock(),
            "{}",
            match provider {
                Provider::Claude => "2.1.347 (Claude Code)",
                Provider::Codex => "codex-cli 0.177.4",
            }
        );
    }
    if args == ["--lab-sleeper"] {
        std::thread::park_timeout(Duration::from_secs(300));
        return Ok(());
    }
    let mut driver: Box<dyn Driver> = match provider {
        Provider::Claude => Box::new(claude::Claude::new(args)?),
        Provider::Codex => Box::new(codex::Codex::new()?),
    };
    let (writer, reader) = mpsc::sync_channel(0);
    let (resume, permit) = mpsc::sync_channel(0);
    std::thread::Builder::new().name("lab-input".into()).spawn(move || {
        let mut input = io::stdin().lock();
        loop {
            let mut line = String::new();
            let result = match input.by_ref().take(32 * 1024 * 1024 + 1).read_line(&mut line) {
                Ok(0) => break,
                Ok(n) if n > 32 * 1024 * 1024 => Err(io::Error::new(io::ErrorKind::InvalidData, "oversize input")),
                Ok(_) => serde_json::from_str::<Value>(&line).map_err(io::Error::from),
                Err(e) => Err(e),
            };
            if writer.send(result).is_err() || permit.recv().is_err() {
                break;
            }
        }
    })?;
    loop {
        let input = if let Some(at) = driver.tick()? {
            match reader.recv_timeout(at.saturating_duration_since(Instant::now())) {
                Ok(line) => line,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) if at <= Instant::now() => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        } else {
            let Ok(line) = reader.recv() else { break };
            line
        };
        driver.input(input?)?;
        if resume.send(()).is_err() {
            break;
        }
    }
    Ok(())
}

trait Driver {
    fn input(&mut self, v: Value) -> io::Result<()>;
    fn tick(&mut self) -> io::Result<Option<Instant>>;
}

fn content(v: &Value) -> &str {
    v.as_str().or_else(|| v.as_array()?.iter().find_map(|p| p["text"].as_str())).unwrap_or_default()
}

fn script(v: &Value) -> (&str, &str) {
    let s = content(v).trim_start();
    s.split_once(char::is_whitespace).map_or((s, ""), |(op, arg)| (op, arg.trim_start()))
}

fn receipt(input: &Value) -> Option<String> {
    let name = content(input).strip_prefix("lab-receipt ")?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_micros();
    Some(format!("received {name} {now}"))
}

fn millis() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

fn id() -> String {
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    let num = SERIAL.fetch_add(1, Ordering::Relaxed);
    let now = millis();
    format!("{:08x}-{:04x}-7000-8000-{:04x}{:08x}", now >> 16, now & 65535, std::process::id() & 65535, num)
}

fn count(arg: &str) -> usize {
    arg.trim().parse::<usize>().unwrap_or(1).min(10000)
}

fn quota(arg: &str) -> [u32; 2] {
    let mut parts = arg.split_whitespace();
    std::array::from_fn(|_| parts.next().and_then(|v| v.trim_end_matches('%').parse::<u32>().ok()).unwrap_or_default().min(100))
}

fn shared_usage(change: Option<[u32; 2]>) -> io::Result<Option<[u32; 2]>> {
    let path = std::env::current_exe()?.with_file_name(".syntra-lab-claude-usage");
    if !path.is_file() {
        return Ok(None);
    }
    if let Some([session, week]) = change {
        let next = path.with_file_name(format!(".syntra-lab-claude-usage-{}", std::process::id()));
        std::fs::write(&next, format!("{session} {week}"))?;
        std::fs::rename(next, path)?;
        return Ok(change);
    }
    let known = std::fs::read_to_string(path)?;
    Ok((!known.is_empty()).then(|| quota(&known)))
}

fn remember(relative: &str, row: Value) -> io::Result<()> {
    let home = match std::fs::read_to_string(std::env::current_exe()?.with_file_name(".syntra-lab-history")) {
        Ok(home) => home,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let file = std::path::Path::new(&home).join(relative);
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::OpenOptions::new().create(true).append(true).open(file)?.write_all(format!("{row}\n").as_bytes())
}

fn remember_later(relative: String, row: Value) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        if let Err(error) = remember(&relative, row) {
            eprintln!("history: {error}");
        }
    });
}

fn resumed(provider: &str) -> io::Result<&'static str> {
    use std::io::Write;
    let path = std::env::current_exe()?.with_file_name(format!(".syntra-lab-{provider}-resumed"));
    writeln!(std::fs::OpenOptions::new().create(true).append(true).open(path)?, "{}", millis())?;
    Ok("task resumed")
}

fn test_limit(provider: &str, change: Option<&str>) -> io::Result<Option<([u32; 2], [u64; 2])>> {
    let path = std::env::current_exe()?.with_file_name(format!(".syntra-lab-{provider}-limit"));
    let data = if let Some(value) = change {
        if value.len() > 64 || !value.bytes().all(|c| c.is_ascii_digit() || c == b' ') {
            return Err(io::Error::other("invalid test limit"));
        }
        std::fs::write(path, value)?;
        value.to_owned()
    } else {
        match std::fs::read_to_string(path) {
            Ok(data) => data,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        }
    };
    let mut parts = data.split_whitespace();
    let now = millis() / 1000;
    let mut usage = [11, 21];
    let mut resets = [now + 18000, now + 604800];
    for i in 0..2 {
        if let Some(at) = parts.next().and_then(|s| s.parse::<u64>().ok()).filter(|at| *at == 0 || *at > now && *at <= 253402300799) {
            usage[i] = 100;
            resets[i] = at;
        }
    }
    Ok(Some((usage, resets)))
}

fn chunks(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let (piece, tail) = rest.split_at(rest.floor_char_boundary(20.min(rest.len())));
        rest = tail;
        Some(piece)
    })
}

#[derive(Clone, Copy)]
enum Step {
    Tool,
    Flood,
}

type Burst = std::iter::RepeatN<Step>;
fn burst(op: &str, arg: &str) -> Burst {
    if op == "flood" {
        std::iter::repeat_n(Step::Flood, count(arg) * 16)
    } else {
        std::iter::repeat_n(Step::Tool, count(arg))
    }
}

static FLOOD: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| "x".repeat(65536));

struct Slow {
    next: Instant,
    end: Instant,
    text: String,
    interval: Option<Duration>,
    replay: Option<(usize, usize)>,
}
impl Slow {
    fn new(arg: &str) -> Self {
        let now = Instant::now();
        let seconds = arg.trim().parse::<f64>().ok().filter(|s| s.is_finite()).unwrap_or(5.).clamp(0., 86400.);
        Self { next: now, end: now + Duration::from_secs_f64(seconds), text: String::new(), interval: None, replay: None }
    }
    fn paced(op: &str, arg: &str) -> Self {
        if op == "slow" {
            return Self::new(arg);
        }
        let now = Instant::now();
        if op == "replay" {
            let mut args = arg.split_whitespace().filter_map(|s| s.parse::<u64>().ok());
            if let (Some(rate @ (500 | 5000)), Some(lane @ 0..24), Some(epoch)) = (args.next(), args.next(), args.next()) {
                let origin = now + Duration::from_millis(epoch.saturating_sub(millis()).min(30000));
                let step = Duration::from_micros(1_000_000 / rate);
                let next = origin + step * lane as u32;
                let end = origin + Duration::from_secs(if rate == 500 { 20 } else { 3 });
                return Self { next, end, interval: Some(step * 24), text: String::new(), replay: Some((lane as usize, 0)) };
            }
        }
        let interval = Duration::from_micros(if op == "burst" { 800 } else { 2000 });
        Self { next: now, end: now + Duration::from_secs(3), text: String::new(), interval: Some(interval), replay: None }
    }
    fn finished(&self, now: Instant) -> bool {
        self.end <= now && (self.interval.is_none() || self.next >= self.end)
    }
    fn advance(&mut self) -> std::borrow::Cow<'static, str> {
        if let Some(interval) = self.interval {
            self.next += interval;
            if let Some((lane, n)) = &mut self.replay {
                let piece = format!("{}c{lane:02}w{n:04}", if *n == 0 { "" } else { " " });
                *n += 1;
                self.text.push_str(&piece);
                return piece.into();
            }
            let chunk = if self.text.is_empty() {
                "start"
            } else if self.next >= self.end {
                " done"
            } else {
                " word"
            };
            self.text.push_str(chunk);
            return chunk.into();
        }
        self.next = (Instant::now() + Duration::from_millis(200)).min(self.end);
        let chunk = "streaming… ";
        self.text.push_str(chunk);
        chunk.into()
    }
}

struct Sleeper(Child);
impl Drop for Sleeper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn child(slot: &mut Option<Sleeper>) -> io::Result<String> {
    let exe = std::env::current_exe()?;
    let mut command = Command::new(&exe);
    if exe.file_stem().is_some_and(|s| s == "syntra-lab") {
        command.arg("fake-claude");
    }
    let child = command.arg("--lab-sleeper").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    let text = format!("child pid {}", child.id());
    *slot = Some(Sleeper(child));
    Ok(text)
}

fn ignore() -> ! {
    loop {
        std::thread::park();
    }
}

const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
const DIFF: &str = "@@ -1,2 +1,2 @@\n alpha\n-beta\n+gamma\n";
const PLAN: &str = "1. Read sample.txt\n2. Replace beta with gamma\n3. Run tests";
const MIXED: &str = "## Проверка\n\n| Stage | Result |\n|---|---|\n| Build | OK |\n\n```rust\nlet value = 42;\n```";
const COMMAND: &str = "git --version";
const OUTPUT: &str = "git version 2.50.0\n";
const QUESTION: &str = "Which language?";
const WORK_TIME: Duration = Duration::from_secs(3);

fn options() -> Value {
    json!([{"label":"English","description":"Use English"},{"label":"Русский","description":"Ответить по-русски"}])
}
