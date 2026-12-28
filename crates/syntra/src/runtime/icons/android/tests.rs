#![allow(clippy::unwrap_used)]
use super::*;
use std::fs;
use syntra_core::ids::NativeId;

const CAPSULE: &[u8] = include_bytes!("../../../../tests/fixtures/capsule.xml");
const LAUNCHER: &str = r#"<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">
<background android:drawable="@color/paper"/>
<foreground android:drawable="@drawable/capsule"/>
<monochrome android:drawable="@drawable/other"/>
</adaptive-icon>"#;

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("syntra-android-icon-{}", NativeId::unique().as_str()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    fn put(&self, path: &str, data: impl AsRef<[u8]>) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }
    fn files(&self) -> Files {
        Files::new(&self.0).unwrap()
    }
    fn icon(&self, text: &str, side: u32) -> Result<DecodedImage> {
        render(&mut self.files(), Path::new("app/src/main/res/mipmap-anydpi-v26/launcher.xml"), text.as_bytes(), side)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn pixel(image: &DecodedImage, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * image.width + x) * 4) as usize;
    image.rgba[i..i + 4].try_into().unwrap()
}

fn save(icon: &DecodedImage, name: &str) {
    if let Some(dir) = std::env::var_os("SYNTRA_SHOTS") {
        fs::create_dir_all(&dir).unwrap();
        fs::write(PathBuf::from(dir).join(format!("{name}.png")), super::super::super::image::encode_png(icon).unwrap()).unwrap();
    }
}

fn raster(text: &str) -> Result<DecodedImage> {
    let source = format!(r#"<vector xmlns:android="http://schemas.android.com/apk/res/android" android:width="20dp" android:height="20dp" android:viewportWidth="20" android:viewportHeight="20">{text}</vector>"#);
    render(&mut Files::isolated(), Path::new("capsule.xml"), source.as_bytes(), 100)
}

#[test]
fn original_capsule_is_centered_rotated_split_and_transparent() {
    let raw = render(&mut Files::isolated(), Path::new("capsule.xml"), CAPSULE, 216).unwrap();
    assert_eq!(raw.original, (108, 108));
    let white = [255; 4];
    assert_eq!(pixel(&raw, 88, 128), white);
    assert_eq!(pixel(&raw, 128, 88), white);
    assert_eq!(pixel(&raw, 108, 108), white);
    for (x, y) in [(0, 0), (111, 105), (135, 135), (82, 82), (144, 72)] {
        assert_eq!(pixel(&raw, x, y)[3], 0, "{x} {y}");
    }
    let mut bounds = (216, 216, 0, 0);
    for y in 0..216 {
        for x in 0..216 {
            if pixel(&raw, x, y)[3] > 128 {
                bounds = (bounds.0.min(x), bounds.1.min(y), bounds.2.max(x), bounds.3.max(y));
            }
        }
    }
    assert!(bounds.0.abs_diff(66) <= 1 && bounds.1.abs_diff(66) <= 1 && bounds.2.abs_diff(149) <= 1 && bounds.3.abs_diff(149) <= 1, "{bounds:?}");
    save(&raw, "capsule-source");
}

#[test]
fn nested_transforms_clip_scope_and_custom_pivot() {
    let result = raster(
        r##"<group android:translateX="5">
        <group android:pivotX="2" android:pivotY="3" android:rotation="90" android:scaleX="2" android:translateY="2">
          <clip-path android:pathData="M2,2H4V7H2Z"/>
          <path android:pathData="M2,3h4v2h-4z" android:fillColor="#0F0"/>
        </group>
        <path android:pathData="M10,1h2v2h-2Z" android:fillColor="#f00"/>
        </group>"##,
    )
    .unwrap();
    assert_eq!(pixel(&result, 30, 35), [0, 255, 0, 255]);
    assert_eq!(pixel(&result, 30, 55), [0; 4]);
    assert_eq!(pixel(&result, 80, 10), [255, 0, 0, 255]);
}

#[test]
fn argb_tint_and_rtl_mirroring_apply_to_the_composite() {
    let image = raster(
        r##"<path android:pathData="M0,0H10V20H0Z" android:fillColor="#8F00" android:fillAlpha="0.5"/>
      <path android:pathData="M10,0H20V20H10Z" android:fillColor="#804080FF"/>"##,
    )
    .unwrap();
    assert_eq!(pixel(&image, 10, 10), [255, 0, 0, 68]);
    assert_eq!(pixel(&image, 90, 10), [64, 128, 255, 128]);
    let bytes = br##"<vector xmlns:android="http://schemas.android.com/apk/res/android" android:autoMirrored="true" android:tint="#00ff00" android:alpha=".5" android:viewportWidth="2" android:viewportHeight="2">
      <path android:fillColor="@android:color/black" android:pathData="M0,0H1V2H0Z"/>
      <path android:fillColor="@android:color/white" android:pathData="M0,0H1V2H0Z"/></vector>"##;
    let left = render(&mut Files::isolated(), Path::new("a.xml"), bytes, 16).unwrap();
    let mut files = Files::isolated();
    let right = Renderer::new(&mut files, Path::new("")).vector(svg::document(bytes).unwrap().root_element(), (16, 16), true).unwrap();
    assert_eq!(pixel(&left, 3, 7), [0, 255, 0, 128]);
    assert_eq!(pixel(&left, 12, 7), [0; 4]);
    assert_eq!(right.pixel(12, 7).unwrap().alpha(), 128);
    assert_eq!(right.pixel(3, 7).unwrap().alpha(), 0);
}

#[test]
fn gradients_even_odd_stroke_and_wrapping_trim() {
    let image=raster(r##"<path xmlns:aapt="http://schemas.android.com/aapt" android:pathData="M0,0H20V15H0Z M5,5H15V10H5Z" android:fillType="evenOdd">
          <aapt:attr name="android:fillColor"><gradient android:startX="0" android:endX="20"><item android:offset="0" android:color="#ff0000"/><item android:offset="1" android:color="#0000ff"/></gradient></aapt:attr>
          </path>
          <path android:pathData="M0,18L20,18" android:strokeColor="#fff" android:strokeWidth="1.5" android:strokeLineCap="round" android:strokeLineJoin="bevel" android:strokeAlpha=".5" android:trimPathStart=".5" android:trimPathEnd="1" android:trimPathOffset=".25"/>"##).unwrap();
    assert!(pixel(&image, 4, 10)[0] > 225 && pixel(&image, 95, 10)[2] > 225);
    assert_eq!(pixel(&image, 50, 40), [0; 4]);
    assert_eq!(pixel(&image, 50, 90), [0; 4]);
    assert!((127..=128).contains(&pixel(&image, 5, 90)[3]));
    assert!((127..=128).contains(&pixel(&image, 95, 90)[3]));
}

#[test]
fn module_local_adaptive_layers_aliases_density_and_optical_safe_area() {
    let files = Fixture::new();
    files.put("app/src/main/res/values/colors.xml", r##"<resources><color name="ink">#234567</color><color name="paper">@color/ink</color><item type="drawable" name="capsule">@drawable/white</item></resources>"##);
    files.put("app/src/main/res/drawable-v24/white.xml", CAPSULE);
    files.put("lib/src/main/res/values/colors.xml", r##"<resources><color name="paper">#f00</color></resources>"##);
    let output = files.icon(LAUNCHER, 216).unwrap();
    save(&output, "capsule-adaptive");
    assert_eq!(pixel(&output, 0, 0), [0; 4]);
    assert_eq!(pixel(&output, 65, 151), [255; 4]);
    assert_eq!(pixel(&output, 108, 15), [35, 69, 103, 255]);
    assert_eq!(pixel(&output, 112, 104), [35, 69, 103, 255]);
    let auto = compose(&mut files.files(), Path::new("app/src/main/res"), "@drawable/capsule", "@color/paper", 216).unwrap();
    assert_eq!(auto, output);
    files.put("app/src/main/res/values/colors.xml", r##"<resources><color name="paper">#f00</color><item type="drawable" name="capsule">@drawable/white</item></resources>"##);
    assert_eq!(pixel(&files.icon(LAUNCHER, 216).unwrap(), 108, 15), [255, 0, 0, 255]);
}

#[test]
fn explicit_transparent_background_keeps_a_visible_foreground() {
    let files = Fixture::new();
    files.put("app/src/main/res/drawable/capsule.xml", CAPSULE);
    let launch = LAUNCHER.replace("@color/paper", "@android:color/transparent");
    let icon = files.icon(&launch, 216).unwrap();
    assert_eq!(pixel(&icon, 65, 151), [255; 4]);
    assert_eq!(pixel(&icon, 108, 15), [0; 4]);
    let hidden = LAUNCHER.replace("@drawable/capsule", "@android:color/transparent").replace("@color/paper", "@android:color/black");
    assert!(files.icon(&hidden, 216).is_err());
}

#[test]
fn bitmap_adaptive_layers_containers_and_selector_default() {
    let files = Fixture::new();
    let png = |rgb: [u8; 4]| super::super::super::image::encode_png(&DecodedImage { width: 3, height: 3, original: (3, 3), rgba: rgb.repeat(9) }).unwrap();
    files.put("app/src/main/res/mipmap-mdpi/mark.png", png([255, 0, 0, 255]));
    files.put("app/src/main/res/mipmap-xxxhdpi/mark.png", png([0, 255, 0, 255]));
    files.put("app/src/main/res/color/paper.xml", r##"<selector xmlns:android="http://schemas.android.com/apk/res/android"><item android:state_pressed="true" android:color="#f00"/><item android:color="#00f"/></selector>"##);
    files.put("app/src/main/res/drawable/capsule.xml", r##"<layer-list xmlns:android="http://schemas.android.com/apk/res/android"><item><inset android:inset="30%"><bitmap android:src="@mipmap/mark"/></inset></item></layer-list>"##);
    let icon = files.icon(LAUNCHER, 100).unwrap();
    assert_eq!(pixel(&icon, 50, 50), [0, 255, 0, 255]);
    assert_eq!(pixel(&icon, 50, 4), [0, 0, 255, 255]);
    let inline = r##"<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android"><background><shape><solid android:color="#fff"/></shape></background>
    <foreground><inset android:inset="35dp"><shape android:shape="oval"><solid android:color="#f00"/></shape></inset></foreground></adaptive-icon>"##;
    let icon = files.icon(inline, 100).unwrap();
    assert_eq!(pixel(&icon, 50, 50), [255, 0, 0, 255]);
    assert_eq!(pixel(&icon, 50, 4), [255; 4]);
}

#[test]
fn resolving_a_known_color_stops_before_unrelated_values_files() {
    let files = Fixture::new();
    files.put("app/src/main/res/values/colors.xml", r##"<resources><color name="paper">#114433</color></resources>"##);
    files.put("app/src/main/res/values/strings.xml", "<resources/>");
    files.put("app/src/main/res/values/aliases.xml", r#"<resources><item name="next" type="color">@color/paper</item></resources>"#);
    files.put("app/src/main/res/drawable/capsule.xml", CAPSULE);
    let mut source = files.files();
    let mut resources = Resources::new(&mut source, Path::new("app/src/main/res"));
    let (_, paths) = resources.resolve("@drawable/capsule").unwrap();
    assert_eq!(paths.len(), 1);
    assert!(resources.files.dependencies.is_empty());
    assert_eq!(resources.resolve("@color/paper").unwrap().0, "#114433");
    assert_eq!(resources.files.dependencies.len(), 1);
    assert_eq!(resources.resolve("@color/next").unwrap().0, "#114433");
    assert_eq!(resources.files.dependencies.len(), 2);
}

#[test]
fn exact_resource_is_found_even_in_a_large_directory() {
    let files = Fixture::new();
    for i in 0..513 {
        files.put(&format!("app/src/main/res/drawable/item_{i}.xml"), b"");
    }
    files.put("app/src/main/res/drawable/capsule.xml", CAPSULE);
    files.put("app/src/main/res/values/ic_launcher_background.xml", r##"<resources><color name="paper">#114433</color></resources>"##);
    assert_eq!(pixel(&files.icon(LAUNCHER, 32).unwrap(), 16, 2), [17, 68, 51, 255]);
}

#[test]
fn invalid_resources_and_cycles_cannot_escape_the_module_or_return_half_an_icon() {
    let files = Fixture::new();
    assert!(files.icon(LAUNCHER, 48).is_err());
    files.put("app/src/main/res/values/colors.xml", r##"<resources><color name="paper">#fff</color></resources>"##);
    assert!(files.icon(LAUNCHER, 48).is_err());
    files.put("app/src/main/res/drawable/capsule.xml", r#"<bitmap xmlns:android="http://schemas.android.com/apk/res/android" android:src="@drawable/capsule"/>"#);
    assert!(files.icon(LAUNCHER, 48).is_err());
    files.put("app/src/main/res/drawable/capsule.xml", CAPSULE);
    files.put("app/src/main/res/values/colors.xml", r#"<resources><color name="paper">@color/second</color><color name="second">@color/paper</color></resources>"#);
    assert!(files.icon(LAUNCHER, 48).is_err());
    files.put("app/src/main/res/values/colors.xml", r#"<resources><color name="paper">@android:color/black</color></resources>"#);
    assert!(files.icon(&LAUNCHER.replace("@drawable/capsule", "@drawable/../capsule"), 48).is_err());
    assert!(files.icon(LAUNCHER, 48).is_ok());
}

#[test]
fn malformed_oversized_and_unrecognized_xml_are_not_icons() {
    for input in ["<application/>", "<vector>", "<shape/>", "<vector viewportHeight=\"NaN\"/>", r#"<!DOCTYPE vector [<!ENTITY x SYSTEM "file:///test">]><vector>&x;</vector>"#] {
        assert!(render(&mut Files::isolated(), Path::new("a.xml"), input.as_bytes(), 32).is_err());
    }
    assert!(render(&mut Files::isolated(), Path::new("a.xml"), &vec![b'a'; svg::MAX_XML + 1], 32).is_err());
    assert!(raster(&r##"<path android:fillColor="#123" android:pathData="M0,0l1,1"/>"##.repeat(1025)).is_err());
    assert!(raster(&format!(r##"<path android:fillColor="#123" android:pathData="M0,0{}"/>"##, "L1,1".repeat(17000))).is_err());
    assert!(matches!(raster(&format!(r##"<path android:fillColor="#123" android:pathData="M0,0H10V10{}"/>"##, "z".repeat(12_000))), Err(Error::TooLarge)));
    assert!(raster(r##"<path android:fillColor="#123" android:pathData="M0,0H10V10Z" onload="event()"/>"##).is_err());
    assert!(raster(r##"<script/><path android:fillColor="#123" android:pathData="M0,0H10V10Z"/>"##).is_err());
}
