#[cfg(windows)]
#[path = "gallery/app.rs"]
mod app;

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::{
        ffi::OsStr,
        fs::{self, File},
        io::BufWriter,
        path::PathBuf,
    };
    use syntra_gfx::shell::WindowOptions;
    let mut args = std::env::args_os().skip(1);
    let mut gallery = app::Gallery::new();
    if let Some(flag) = args.next() {
        let path = PathBuf::from(args.next().filter(|_| flag == "--shot" && args.next().is_none()).ok_or("gallery --shot <path>")?);
        let prefix = if path.extension() == Some(OsStr::new("png")) { path.with_extension("") } else { path.join("gallery") };
        if let Some(dir) = prefix.parent() {
            fs::create_dir_all(dir)?;
        }
        for percent in [100, 150, 200] {
            let scale = percent as f32 / 100.;
            let image = syntra_windows::render_offscreen(&mut gallery, 1080 * percent / 100, 680 * percent / 100, scale, true)?;
            let mut filename = prefix.as_os_str().to_owned();
            filename.push(format!("-{percent}.png"));
            let file = File::create(filename)?;
            let mut encoder = png::Encoder::new(BufWriter::new(file), image.width, image.height);
            encoder.set_color(png::ColorType::Rgba);
            let mut writer = encoder.write_header()?;
            writer.write_image_data(&image.rgba)?;
            writer.finish()?;
        }
    } else {
        syntra_windows::run(gallery, WindowOptions { title: "Syntra • Gallery".into(), width: 1080., height: 680., min_width: 860., min_height: 630., placement: None, visible: true })?;
    }
    Ok(())
}

#[cfg(not(windows))]
fn main() {}
