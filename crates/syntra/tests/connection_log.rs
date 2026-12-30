#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::diagnostics::Recorder;

fn field<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    line.split(' ').find_map(|part| part.strip_prefix(name)?.strip_prefix('='))
}

#[test]
fn the_log_links_each_provider_process_to_its_host() {
    let shop = Workshop::new();
    let folder = shop.0.join("logs");
    let recorder = Recorder::start(folder.clone()).unwrap();
    let mut s = shop.start(false, 1440, 900, 1.);
    s.say(0, "text ready");
    s.answer("ready");
    s.say(0, "/btw What is the project?");
    s.wait("side answer", |tree| has(tree, Role::Button, "Insert last answer"));
    s.close();
    recorder.finish();
    let path = std::fs::read_dir(&folder).unwrap().map(|entry| entry.unwrap().path()).find(|path| path.extension().is_some_and(|extension| extension == "log")).unwrap();
    let text = std::fs::read_to_string(path).unwrap();
    let events = |code: &str| text.lines().filter(|line| line.split(' ').nth(3) == Some(code)).collect::<Vec<_>>();
    let hosts: Vec<_> = events("host.connect").into_iter().map(|line| field(line, "id").unwrap_or_else(|| panic!("{text}"))).collect();
    let launches: Vec<_> = events("provider.launch").into_iter().map(|line| (field(line, "id").unwrap(), field(line, "host").unwrap())).collect();
    let spawned = events("provider.spawned");
    assert!(!spawned.is_empty() && !hosts.is_empty(), "{text}");
    assert!(launches.iter().any(|launch| !spawned.iter().any(|line| field(line, "id") == Some(launch.0))), "the side question process is missing: {text}");
    for line in spawned.into_iter().chain(events("provider.exited")) {
        let id = field(line, "id").unwrap();
        let host = launches.iter().find(|launch| launch.0 == id).unwrap_or_else(|| panic!("{text}")).1;
        assert!(hosts.contains(&host), "{text}");
    }
}
