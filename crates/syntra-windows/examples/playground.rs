#[cfg(windows)]
#[path = "playground/scene.rs"]
mod scene;

#[cfg(windows)]
fn main() -> Result<(), syntra_windows::WindowsError> {
    syntra_windows::run(scene::Playground::default(), syntra_gfx::shell::WindowOptions { title: "Syntra • Playground".into(), width: 1200., height: 550., min_width: 940., min_height: 500., placement: None, visible: true })
}
#[cfg(not(windows))]
fn main() {}
