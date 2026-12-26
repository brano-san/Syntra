#[cfg(target_os = "linux")]
#[path = "playground/scene.rs"]
mod scene;

#[cfg(target_os = "linux")]
fn main() -> Result<(), melro_linux::LinuxError> {
    melro_linux::run(scene::Playground::default(), melro_gfx::shell::WindowOptions { title: "Melro • Playground".into(), width: 1200., height: 550., min_width: 940., min_height: 500., placement: None, visible: true })
}
#[cfg(not(target_os = "linux"))]
fn main() {}
