mod stage;

use melro_gfx::a11y::Role;
use stage::{Stage, describe, fake_providers};

#[test]
fn first_chat() {
    let folder = std::env::temp_dir().join(format!("melro-stage-{}", std::process::id()));
    let project = folder.join("Orchard");
    std::fs::create_dir_all(&project).unwrap();
    fake_providers(&folder.join("bin"));
    // SAFETY: No other thread runs yet.
    unsafe { std::env::set_var("MELRO_DATA", folder.join("data")) };
    let mut stage = Stage::open(false, 1280, 800, 1.0);
    stage.settle();
    stage.shot("01-start");
    println!("{}", describe(&stage.tree()));
    let _ = Role::Button;
    stage.close();
    let _ = std::fs::remove_dir_all(folder);
}
