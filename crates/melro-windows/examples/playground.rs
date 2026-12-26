#[cfg(windows)]
#[path = "playground/scene.rs"]
mod scene;

#[cfg(windows)]
fn main() -> Result<(), melro_windows::WindowsError> {
    melro_windows::run(scene::Playground::default(), melro_gfx::shell::WindowOptions { title: "Melro • Playground".into(), width: 1200., height: 550., min_width: 940., min_height: 500., placement: None, visible: true })
}
#[cfg(not(windows))]
fn main() {}
