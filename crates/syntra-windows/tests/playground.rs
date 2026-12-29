#![cfg(windows)]
#[path = "../examples/playground/scene.rs"]
mod scene;

#[test]
fn screenshots() -> Result<(), Box<dyn std::error::Error>> {
    let shots = std::env::var_os("SYNTRA_SHOTS").map(std::path::PathBuf::from);
    for scale in [1.0, 1.25, 1.5, 2.0] {
        let image = syntra_windows::render_offscreen(&mut scene::Playground::selected(), (1200. * scale) as u32, (550. * scale) as u32, scale, true)?;
        assert_eq!(image.rgba.len(), (image.width * image.height * 4) as usize);
        assert!(image.rgba.as_chunks::<4>().0.iter().filter(|p| p[0] < 100).count() > 15000);
        let Some(dir) = &shots else { continue };
        std::fs::create_dir_all(dir)?;
        let file = std::fs::File::create(dir.join(format!("gfx-{scale:.2}.png")))?;
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), image.width, image.height);
        encoder.set_color(png::ColorType::Rgba);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&image.rgba)?;
        writer.finish()?;
    }
    Ok(())
}
