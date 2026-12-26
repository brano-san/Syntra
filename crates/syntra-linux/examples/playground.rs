#[cfg(target_os = "linux")]
#[path = "playground/scene.rs"]
mod scene;

#[cfg(target_os = "linux")]
fn main() -> Result<(), syntra_linux::LinuxError> {
    syntra_linux::run(scene::Playground::default(), syntra_gfx::shell::WindowOptions { title: "Syntra • Playground".into(), width: 1200., height: 550., min_width: 940., min_height: 500., placement: None, visible: true })
}
#[cfg(not(target_os = "linux"))]
fn main() {}
