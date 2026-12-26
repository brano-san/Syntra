#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods};
use syntra_core::ids::{ProjectId, WorkspaceId};
use syntra_core::records::{Project, Workspace};
use syntra_core::target::{Target, TargetPath};
use syntra_store::Store;
#[test]
fn duplicate_names_show_computer_and_distro() {
    let shop = Workshop::new();
    let data = shop.0.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let store = Store::open(data.join("syntra.db")).unwrap();
    for (order, target) in [(1, Target::Local), (2, Target::wsl("registration", "Debian", "dev"))] {
        let root = TargetPath { target, path: "/home/dev/Orchard".into() };
        let workspaces = vec![Workspace { id: WorkspaceId(order + 5), root }];
        store.create_project(Project { id: ProjectId(order), name: "Orchard".into(), workspaces, order: order as i64, icon_revision: 0, has_icon: false, archived: false, collapsed: false }).unwrap().wait().unwrap();
    }
    drop(store);
    let mut s = Stage::open(false, 1280, 720, 1.);
    for label in ["Local", "Локально"] {
        let local = format!("Orchard · {label}");
        s.wait("same project name on different computers", |t| has(t, Role::TreeItem, &local) && has(t, Role::TreeItem, "Orchard · WSL · dev@Debian"));
        s.click(Role::Button, if label == "Local" { "Project ·" } else { "Проект ·" });
        assert!(has(&s.tree(), Role::MenuItem, &local));
        assert!(has(&s.tree(), Role::MenuItem, "Orchard · WSL · dev@Debian"));
        s.shot(&format!("audit-targets-{label}"));
        s.key(Key::Escape, Mods::NONE);
        if label == "Local" {
            s = s.restart(true, 1.)
        }
    }
    s.close();
}
