#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use serde_json::json;
use stage::*;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use syntra::owner::Owner;
use syntra::shell::Shell;
use syntra_core::event::ProviderKind;
use syntra_core::records::{DefaultModel, ProviderDefaults};
use syntra_core::target::Target;
use syntra_gfx::a11y::{Role, Tree};
use syntra_gfx::input::{Event, Key, Mods};
use syntra_store::Store;

const LOST: [&str; 2] = ["connection lost", "Delivery is uncertain"];

fn wait(s: &mut Stage, what: &str, ready: impl Fn(&Tree) -> bool) {
    let start = Instant::now();
    loop {
        s.step(Duration::from_millis(50));
        let tree = s.tree();
        for text in LOST {
            assert!(!tree.nodes.iter().any(|n| shows(n, text)), "{text} while waiting for {what}");
        }
        if ready(&tree) {
            return;
        }
        if start.elapsed().as_secs() >= 45 {
            s.shot("zcode-background-timeout");
            panic!("Timed out waiting for {what}\n{}", describe(&tree));
        }
    }
}

fn text(t: &Tree, expected: &str) -> bool {
    t.nodes.iter().any(|n| shows(n, expected))
}

fn printed(t: &Tree, output: &str, command: &str) -> bool {
    t.nodes.iter().any(|n| shows(n, output) && !shows(n, command))
}

fn running(t: &Tree) -> bool {
    has(t, Role::Button, "Stop")
}

fn launch_job(s: &mut Stage, job: u32) {
    s.say(0, &format!("launch job {job}"));
    wait(s, "launched job", |t| text(t, &format!("Started number {job}")) && !running(t));
    wait(s, "approval inside the background turn", |t| has(t, Role::Button, "Allow once"));
    assert!(running(&s.tree()));
}

fn advise(s: &mut Stage, advice: &str) {
    wait(s, "running turn", running);
    s.event(Event::Text(advice.into()));
    wait(s, "guidance button", |t| has(t, Role::Button, "Steer"));
    s.click(Role::Button, "Steer");
    wait(s, "sent guidance", |t| text(t, advice) && !has(t, Role::Button, "Steer"));
}

fn guided_turns(s: &mut Stage) {
    s.say(0, "long task");
    advise(s, "advice tabs");
    assert!(!text(&s.tree(), "Long task finished"));
    wait(s, "guided tool turn", |t| text(t, "Followed advice tabs") && !running(t));
    assert!(!text(&s.tree(), "Long task finished"));
    s.shot("zcode-guided-turn");
    s.say(0, "long answer");
    advise(s, "advice spaces");
    wait(s, "guided answer", |t| text(t, "Long answer finished") && text(t, "Followed advice spaces") && !running(t));
    s.say(0, "long task");
    advise(s, "advice nothing");
    s.click(Role::Button, "Stop");
    wait(s, "guidance left unread", |t| text(t, "so it was not run") && !running(t));
    s.shot("zcode-guidance-unread");
    s.ctrl('a');
    s.text("question fourth");
    s.key(Key::Enter, Mods::NONE);
    wait(s, "answer after unread guidance", |t| text(t, "Answer to fourth") && !running(t));
    assert!(!text(&s.tree(), "Followed advice nothing"));
    s.say(0, "long task");
    wait(s, "turn to stop", running);
    s.say(0, "question sixth");
    wait(s, "stop and send", |t| has(t, Role::Button, "Stop and send"));
    s.shot("zcode-stop-and-send");
    s.click(Role::Button, "Stop and send");
    wait(s, "answer after the stopped turn", |t| text(t, "Answer to sixth") && !running(t));
    assert!(!text(&s.tree(), "Long task finished"));
}

fn follow(s: &mut Stage) {
    s.step(Duration::from_millis(400));
    if has(&s.tree(), Role::Button, "Jump to latest") {
        s.click(Role::Button, "Jump to latest");
    }
}

fn live_details(s: &mut Stage) {
    s.say(0, "todo list");
    wait(s, "task list", |t| text(t, "List is ready") && text(t, "Write report") && !running(t));
    s.shot("zcode-task-list");
    s.say(0, "missing file");
    wait(s, "missing file", |t| text(t, "File is missing") && !running(t));
    s.click(Role::ToggleButton, "no-such-file.txt");
    let step = nodes(&s.tree(), Role::ToggleButton).iter().find(|n| n.name.starts_with("Read · ")).unwrap().bounds;
    s.hit(step);
    wait(s, "reason of the failed read", |t| text(t, "not exist") || text(t, "not found"));
    s.shot("zcode-tool-error");
    s.click(Role::ToggleButton, "Action · Read");
    follow(s);
    s.say(0, "live output");
    wait(s, "running command", |t| has(t, Role::ToggleButton, "echo early line"));
    follow(s);
    s.click(Role::ToggleButton, "echo early line");
    wait(s, "output of the running command", |t| printed(t, "early line", "echo"));
    assert!(running(&s.tree()) && !printed(&s.tree(), "late line", "echo"));
    s.shot("zcode-live-output");
    wait(s, "finished command", |t| text(t, "Output is over") && !running(t));
    assert!(printed(&s.tree(), "late line", "echo"));
    s.click(Role::ToggleButton, "echo early line");
    follow(s);
    s.say(0, "endless job");
    wait(s, "listed background command", |t| has(t, Role::Button, "1 task") && text(t, "Endless started") && !running(t));
    s.click(Role::Button, "1 task");
    wait(s, "stop of one background command", |t| has(t, Role::MenuItem, "Stop · "));
    s.shot("zcode-background-job");
    s.click(Role::MenuItem, "Stop · ");
    wait(s, "stopped background command", |t| !has(t, Role::Button, "1 task"));
    if has(&s.tree(), Role::Menu, "") {
        s.key(Key::Escape, Mods::NONE);
    }
    s.shot("zcode-background-job-stopped");
    s.say(0, "drop stream");
    wait(s, "partial answer", |t| text(t, "Broken beginning"));
    wait(s, "recovered answer", |t| text(t, "Whole answer") && !running(t));
    assert!(!text(&s.tree(), "Broken beginning"));
    s.say(0, "fill context");
    wait(s, "full context", |t| text(t, "Context is full") && !running(t));
    s.say(0, "question seventh");
    wait(s, "answer after compaction", |t| text(t, "Answer to seventh") && !running(t));
    assert!(text(&s.tree(), "Context automatically compacted"));
    s.shot("zcode-auto-compaction");
}

#[test]
#[ignore = "Needs Node 24, Git Bash and a compatible ZCode CLI. Uses a loopback model and a fresh profile."]
fn background_turns_are_visible_stoppable_and_keep_sent_messages() {
    let cli = PathBuf::from(std::env::var_os("SYNTRA_TEST_ZCODE").unwrap());
    assert!(cli.is_absolute() && cli.is_file());
    let node = PathBuf::from(std::env::var_os("SYNTRA_TEST_NODE").unwrap());
    assert!(node.is_absolute() && node.is_file());
    let shop = Workshop::new();
    let mut folders = vec![shop.0.join(".local/bin"), node.parent().unwrap().to_owned()];
    folders.extend(if cfg!(windows) { ["C:/Program Files/Git/bin", "C:/Program Files/Git/usr/bin", "C:/Windows/System32"].map(PathBuf::from).to_vec() } else { ["/usr/bin", "/bin"].map(PathBuf::from).to_vec() });
    let path = std::env::join_paths(folders).unwrap();
    // SAFETY: This single-test binary configures its isolated profile before starting the desktop or any worker threads.
    unsafe {
        std::env::set_var("PATH", path);
        std::env::set_var("ZCODE_DATA_BASE_DIR", &shop.0);
        std::env::set_var("ZCODE_STORAGE_DIR", shop.0.join(".zcode"));
        for var in [
            "ZCODE_HOME",
            "ZCODE_CREDENTIALS_FILE",
            "ZCODE_PERSONAL_PROVIDER_CONFIG_FILE",
            "ZCODE_BUILTIN_PROVIDER_CONFIG_FILE",
            "ZCODE_BUILTIN_PROVIDER_BUNDLED_CONFIG_FILE",
            "ZAI_API_KEY",
            "ZHIPUAI_API_KEY",
            "OPENAI_API_KEY",
            "ANTHROPIC_API_KEY",
            "NODE_OPTIONS",
            "NODE_PATH",
        ] {
            std::env::remove_var(var);
        }
    }
    let mut server = Command::new(node).args(["-e", include_str!("zcode/background.cjs")]).current_dir(&shop.0).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut port = String::new();
    BufReader::new(server.stdout.take().unwrap()).read_line(&mut port).unwrap();
    let port = port.trim().parse::<u16>().unwrap();
    let config = shop.0.join(".zcode/v2");
    std::fs::create_dir_all(&config).unwrap();
    let personal = json!({"schemaVersion":1,"config":{
        "providerConfigRules":{"providerRules":[{"providerId":"fixture","config":{"group":"standard-personal","personalModelIds":["glm-test"],
        "access":{"type":"api-key","apiKey":"loopback-only"},"api":{"type":"openai-chat-completions","baseUrl":format!("http://127.0.0.1:{port}/v1")}}}]},
        "modelConfigRules":{"providerModelRules":[],"manualProviderModelRules":[]},
        "defaultModelSelection":{"providerId":"fixture","modelId":"glm-test"}}});
    std::fs::write(config.join("provider_config.json"), personal.to_string()).unwrap();
    shop.use_provider_defaults();
    {
        let store = Store::open(shop.0.join("data/syntra.db")).unwrap();
        let mut settings = store.snapshot().unwrap().wait().unwrap().settings;
        settings.claude = false;
        settings.codex = false;
        settings.zcode = true;
        settings.preferred = ProviderKind::ZCode;
        settings.provider_paths.push((ProviderKind::ZCode, Target::Local, cli.into_os_string().into_string().unwrap()));
        settings.provider_defaults.insert(ProviderKind::ZCode, ProviderDefaults { model: DefaultModel::Id("fixture/glm-test".into()), effort: None });
        store.save_settings(settings).unwrap().wait().unwrap();
    }
    let owner = Owner::claim().unwrap().unwrap();
    let mut s = Stage::open_shell(Shell::new(false).with_owner(Some(owner)), false, 1440, 1000, 1.25);
    s.wait("initial tab", |t| has(t, Role::Edit, ""));
    shop.add(&mut s, "Orchard");
    wait(&mut s, "model catalog", |t| nodes(t, Role::Button).iter().any(|n| n.name.contains("glm-test") && n.name.contains("Max")));
    let project = shop.0.join("Orchard");

    let part = std::env::var("SYNTRA_TEST_ZCODE_PART").unwrap_or_default();
    if matches!(part.as_str(), "" | "guidance") {
        guided_turns(&mut s);
    }
    if matches!(part.as_str(), "" | "details") {
        live_details(&mut s);
    }
    if matches!(part.as_str(), "guidance" | "details") {
        s.event(Event::SessionEnding);
        s.close();
        drop(server.stdin.take());
        assert!(server.wait().unwrap().success());
        return;
    }

    launch_job(&mut s, 1);
    s.shot("zcode-background-approval");
    assert!(!project.join("autonomous-1.txt").exists());
    s.click(Role::Button, "Allow once");
    wait(&mut s, "background file", |_| project.join("autonomous-1.txt").exists());
    assert!(running(&s.tree()));
    wait(&mut s, "background answer", |t| text(t, "Autonomous result 1") && !running(t));
    s.shot("zcode-background-finished");

    launch_job(&mut s, 2);
    s.click(Role::Button, "Allow once");
    wait(&mut s, "second background file", |_| project.join("autonomous-2.txt").exists());
    s.say(0, "question second");
    assert!(running(&s.tree()));
    s.shot("zcode-background-sent-during");
    wait(&mut s, "both answers", |t| text(t, "Autonomous result 2") && text(t, "Answer to second") && !running(t));
    s.shot("zcode-background-answered");

    launch_job(&mut s, 3);
    s.click(Role::Button, "Stop");
    wait(&mut s, "stopped background turn", |t| text(t, "Stopped") && !running(t));
    assert!(!project.join("autonomous-3.txt").exists());
    s.say(0, "question third");
    wait(&mut s, "answer after stop", |t| text(t, "Answer to third") && !running(t));

    s.say(0, "launch agent");
    wait(&mut s, "agent launch", |t| text(t, "Agent started") && !running(t));
    wait(&mut s, "approval after the parent turn", |t| has(t, Role::Button, "Allow once"));
    assert!(!project.join("child.txt").exists());
    s.shot("zcode-background-agent-approval");
    s.click(Role::Button, "Allow once");
    wait(&mut s, "agent report", |t| text(t, "Agent report received") && !running(t));
    assert!(project.join("child.txt").exists());
    s.shot("zcode-background-agent-finished");

    s.event(Event::SessionEnding);
    s.close();
    drop(server.stdin.take());
    assert!(server.wait().unwrap().success());
}
