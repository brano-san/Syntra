#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg(windows)]
mod stage;
#[allow(dead_code)]
#[path = "stage/wsl.rs"]
mod wsl;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::MouseButton;

#[test]
#[ignore = "requires the isolated WSL stage with test providers and SYNTRA_HOSTD"]
fn explicitly_picked_vector_survives_removal_of_the_wsl_source() {
    let remote = wsl::Project::new("Capsule", "");
    let file = remote.path.join("foreground.xml");
    std::fs::write(&file, include_bytes!("fixtures/capsule.xml")).unwrap();
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 800, 1.);
    s.click(Role::Button, "Add project");
    s.pick(vec![remote.path.clone()]);
    s.wait("WSL project", |t| has(t, Role::TreeItem, "Capsule"));
    let at = center(s.node(Role::TreeItem, "Capsule").bounds);
    s.press(at, MouseButton::Right);
    s.release(at, MouseButton::Right);
    s.click(Role::MenuItem, "Choose icon");
    s.pick(vec![file]);
    let check = |s: &mut Stage| {
        s.wait("project", |t| has(t, Role::TreeItem, "Capsule"));
        let start = std::time::Instant::now();
        loop {
            s.step(std::time::Duration::from_millis(40));
            let r = s.node(Role::TreeItem, "Capsule").bounds;
            let y = center(r).1;
            let frame = s.pixels();
            if [(36., y + 3.), (43., y - 4.)].iter().all(|&(x, y)| s.sample(&frame, x, y)[0] > 223) && s.sample(&frame, 35., y - 5.)[0] < 170 {
                break;
            }
            if let Some(alert) = s.find(Role::Alert, "") {
                panic!("{}", alert.name)
            }
            if start.elapsed() >= PATIENCE {
                s.shot("wsl-timeout");
                panic!("{}", describe(&s.tree()));
            }
        }
    };
    check(&mut s);
    s.shot("wsl-vector");
    s.close();
    drop(remote);
    let mut s = Stage::open(false, 1280, 800, 1.);
    check(&mut s);
    s.close();
}
