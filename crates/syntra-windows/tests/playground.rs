#![cfg(windows)]
#[path = "../examples/playground/scene.rs"]
mod scene;

#[test]
fn screenshots() -> Result<(), Box<dyn std::error::Error>> {
    let dir = if std::path::Path::new("E:/mr/reports").exists() { std::path::PathBuf::from("E:/mr/reports/shots") } else { std::env::temp_dir().join("syntra-shots") };
    std::fs::create_dir_all(&dir)?;
    for scale in [1.0, 1.25, 1.5, 2.0] {
        let image = syntra_windows::render_offscreen(&mut scene::Playground::selected(), (1200. * scale) as u32, (550. * scale) as u32, scale, true)?;
        assert_eq!(image.rgba.len(), (image.width * image.height * 4) as usize);
        assert!(image.rgba.as_chunks::<4>().0.iter().filter(|p| p[0] < 100).count() > 15000);
        let file = std::fs::File::create(dir.join(format!("gfx-{scale:.2}.png")))?;
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), image.width, image.height);
        encoder.set_color(png::ColorType::Rgba);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&image.rgba)?;
        writer.finish()?;
    }
    Ok(())
}
