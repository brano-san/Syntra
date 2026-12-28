#![allow(clippy::unwrap_used)]
use super::*;

#[test]
fn svg_raster_preserves_aspect_transparency_and_local_paint() {
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="16" viewBox="0 0 32 16">
    <defs>
      <linearGradient id="a"><stop stop-color="#f00" /><stop offset="1" stop-color="#00f" /></linearGradient>
      <path id="b" style="fill:url(#a);stroke-dasharray:none" d="M1 1H31V15H1Z" />
    </defs><use href="#b" opacity=".5"/></svg>"##;
    let image = render(svg, 64).unwrap();
    assert_eq!((image.width, image.height, image.original), (64, 32, (32, 16)));
    assert_eq!(image.rgba[3], 0);
    let at = (10 * 64 + 4) * 4;
    assert!((126..=129).contains(&image.rgba[at + 3]));
    assert!(image.rgba[at] > 225 && image.rgba[at + 2] < 25);
}

#[test]
fn blocks_external_or_recursive_svg_content() {
    for case in [
        r#"<image href="file:///not-an-icon"/>"#,
        r#"<image href="data:image/svg+xml;base64,aGVsbG8="/>"#,
        r#"<use href="https://invalid.test/image.svg#id"/>"#,
        r#"<style>@import "https://invalid.test/style";</style>"#,
        r#"<script/>"#,
        r#"<path onload="event()" d="M1 1L2 2Z"/>"#,
        r#"<g OnClick="event()"/>"#,
        r##"<g id="a"><use href="#a"/><use href="#a"/></g>"##,
        r#"<filter width="40000" height="40000"/>"#,
        r#"<rect style="filter:blur(10000px)"/>"#,
        r#"<style>.x { fill:red; }<!-- comment -->@import 'https://invalid.test/style';</style>"#,
        r#"<path d="M1,1 A1e100 10 0 0 1 4,4"/>"#,
    ] {
        let doc = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 4 4"><rect width="4" height="4"/>{case}</svg>"#);
        assert!(render(doc.as_bytes(), 16).is_err(), "{case}");
    }
    assert!(render(br#"<!DOCTYPE svg [<!ENTITY x SYSTEM "file:///test">]><svg>&x;</svg>"#, 16).is_err());
    assert!(render(br#"<resources/>"#, 16).is_err());
    assert!(render(&vec![b'a'; MAX_XML + 1], 16).is_err());
}

#[test]
fn repeated_close_commands_are_bounded_before_curve_expansion() {
    let mut remaining = 16384;
    validate_path("M0 0H2V2ZzZzZzZzM1 1H3V3ZzZzZzZz", &mut remaining).unwrap();
    assert!(matches!(validate_path("M0 0H2V2ZzZzZzZzZ", &mut remaining), Err(Error::TooLarge)));
    let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><path d="M0 0H3V3{}"/></svg>"#, "Z".repeat(12_000));
    assert!(matches!(render(svg.as_bytes(), 16), Err(Error::TooLarge)));
}
