use std::{
    env,
    fs::File,
    io::{self, BufReader, BufWriter},
    path::PathBuf,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    const SOURCE: &str = "../../assets/icon/hicolor/1024x1024/apps/syntra.png";
    const SIDE: usize = 320;
    println!("cargo:rerun-if-changed={SOURCE}");
    let mut image = png::Decoder::new(BufReader::new(File::open(SOURCE)?)).read_info()?;
    let mut data = vec![0; 1024 * 1024 * 3];
    let info = image.next_frame(&mut data)?;
    if (info.width, info.height, info.bit_depth, info.color_type) != (1024, 1024, png::BitDepth::Eight, png::ColorType::Rgb) {
        return Err(io::Error::other("expected RGB8 master icon at 1024 px").into());
    }
    let mut pixels = Vec::with_capacity(SIDE * SIDE * 3);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let mut rgb = [0u32; 3];
            for sy in y * 16 / 5..((y + 1) * 16).div_ceil(5) {
                for sx in x * 16 / 5..((x + 1) * 16).div_ceil(5) {
                    let span = |dst: usize, src: usize| (((dst + 1) * 16).min((src + 1) * 5) - (dst * 16).max(src * 5)) as u32;
                    let p = &data[3 * (sy * 1024 + sx)..];
                    let weight = span(x, sx) * span(y, sy);
                    for i in 0..3 {
                        rgb[i] += u32::from(p[i]) * weight;
                    }
                }
            }
            pixels.extend(rgb.map(|v| ((v + 128) / 256) as u8));
        }
    }
    let path = PathBuf::from(env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("missing Cargo output directory"))?).join("about.png");
    let mut encoder = png::Encoder::new(BufWriter::new(File::create(path)?), SIDE as u32, SIDE as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_compression(png::Compression::High);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&pixels)?;
    writer.finish()?;
    Ok(())
}
