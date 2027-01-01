#![allow(clippy::unwrap_used)]
use super::*;

fn path(s: &str) -> TargetPath {
    TargetPath { target: Target::Local, path: s.into() }
}

fn file(name: &str, line: Option<u32>, text: &str) -> Viewer {
    let mut v = Viewer::new(1, path(name), line, Some(&path("/project")));
    v.loaded(1, FilePreview::Text { text: text.into(), truncated: false });
    v
}

#[test]
fn formats_position_and_bounded_source_fallback() {
    for name in ["README.MD", "about.MARKdown", "test.MkD", "CHANGELOG.MDOWN"] {
        let v = file(name, None, "# A\n");
        assert!(v.page.rendered && v.rich.is_some());
    }
    assert!(file("sample.md.txt", None, "# A").rich.is_none());
    assert!(file("large.md", None, &"a".repeat(MAX_RICH_BYTES + 1)).rich.is_none());
    assert!(file("large.md", None, &"x\n".repeat(MAX_RICH_LINES + 1)).rich.is_none());
    let mut v = file("README.md", Some(2), "a\r\nb\r\nк\n");
    assert!(!v.page.rendered && v.rich.is_some());
    assert_eq!(v.lines, [0, 3, 6]);
    assert_eq!(v.reveal, Some(1));
    v.page.scroll.carry(2.);
    v.mode(true);
    assert_eq!(v.page.position, at(6));
    v.mode(false);
    assert_eq!(v.page.scroll.offset(), 2.);
    v.loaded(1, FilePreview::Text { text: "# A".into(), truncated: true });
    assert!(v.rich.is_none());
}

#[test]
fn local_fragment_unicode_search_and_snapshot_navigation() {
    let text = "# A\n\n## Первый опыт\n\nтест\n\n## Первый опыт\n\nТЕСТ\n";
    let mut v = file("/project/docs/readme.md", None, text);
    let mut effects = vec![];
    v.link("#первый-опыт-1".into(), &mut effects);
    assert_eq!(v.page.position, at(text.rfind("Первый").unwrap()));
    v.travel(true);
    assert_eq!(v.page.position, at(0));
    v.travel(false);
    assert_eq!(v.page.position, at(text.rfind("Первый").unwrap()));
    v.search("тест");
    assert_eq!(v.page.position, at(text.find("тест").unwrap()));
    v.next(false);
    assert_eq!(v.page.position, at(text.find("ТЕСТ").unwrap()));
    v.next(true);
    assert_eq!(v.page.position, at(text.find("тест").unwrap()));
    v.link("#L4".into(), &mut effects);
    assert_eq!(v.reveal, Some(3));
    assert!(!v.page.rendered);
    assert!(effects.is_empty());
}

#[test]
fn navigation_rejects_late_replies_and_retains_only_bounded_source_snapshots() {
    let mut v = file("/project/doc.md", None, "# A");
    for i in 2..40 {
        v.visit(Page::new(i, path("other.md"), None));
        v.loaded(i, FilePreview::Text { text: "# B".into(), truncated: false });
    }
    assert_eq!(v.back.len(), HISTORY);
    v.visit(Page::new(40, path("loading.md"), None));
    v.travel(true);
    v.loaded(40, FilePreview::Binary);
    assert_eq!(v.page.key, 39);
    assert!(v.page.rendered && v.forward.is_empty());
}

#[test]
fn document_urls_preserve_fragments_and_literal_hashes() {
    for name in ["https://example.org/doc.md#section", "docs/thing#2.md", "docs/#part/title.md", "a.md#section/path", "readme.md#word/other.rs"] {
        let mut link = name.to_string();
        assert_eq!(document_link(&mut link), None);
        assert_eq!(link, name);
    }
    let mut link = "docs/guide.md#%D0%93лава".to_string();
    assert_eq!(document_link(&mut link), Some("Глава".into()));
    assert_eq!(link, "docs/guide.md");
    let mut link = "docs/guide.md#L80-L92".to_string();
    assert_eq!(document_link(&mut link), None);
    assert_eq!(link, "docs/guide.md:80");
    assert_eq!(path_from(r"C:\project\docs\file.md", "guide.md"), r"C:\project\docs\guide.md");
    assert_eq!(path_from(r"C:\docs\file.md", r"D:\work\a.md"), r"D:\work\a.md");
    assert_eq!(decoded("figure%23%201.png"), "figure# 1.png");
}

#[test]
fn linked_files_and_images_use_document_directory_but_keep_the_project_access_boundary() {
    let target = Target::wsl("guid", "Debian", "dev");
    let source = TargetPath { target: target.clone(), path: "/project/docs/design/readme.md".into() };
    let root = TargetPath { target: target.clone(), path: "/project".into() };
    let mut v = Viewer::new(1, source.clone(), None, Some(&root));
    let mut out = vec![];
    v.link("../code%20example.rs#L27".into(), &mut out);
    assert!(matches!(out.first(), Some(Effect::ResolveLink {target:t,base,link,..}) if *t==target && base=="/project" && link=="/project/docs/design/../code example.rs:27"));
    let image = |name: &str| Effect::DecodeImage { key: 1, target: target.clone(), base: source.path.to_string(), source: ImageSource::Path(name.into()), max_side: 640 };
    assert!(matches!(v.image(image(&decoded("../assets/figure%23%201.png"))), Effect::DecodeImage{target:t,base,source:ImageSource::Path(path),..} if t==target && base=="/project" && path=="/project/docs/design/../assets/figure# 1.png"));
    assert!(matches!(v.image(image("/outside/secret.png")),Effect::DecodeImage{base,source:ImageSource::Path(path),..} if base=="/project" && path=="/outside/secret.png"));
    assert!(matches!(v.image(image("//example.org/pixel.png")), Effect::DecodeImage { source: ImageSource::Remote(_), .. }));
    let mismatch = Viewer::new(1, source.clone(), None, Some(&path("C:/wrong")));
    assert!(matches!(mismatch.image(image("anything.png")), Effect::DecodeImage { source: ImageSource::Remote(_), .. }));
}

#[test]
fn copying_the_largest_preview_uses_only_the_open_document() {
    let source = "a".repeat(MAX_RICH_BYTES);
    let mut v = file("/project/readme.md", None, &source);
    let rich = v.rich.as_mut().unwrap();
    let mut effects = vec![];
    let ctx = doc::DocContext { root: &v.page.source, status: &SessionStatus::default(), budget: &doc::LayoutBudget::default(), find: "", images: &[], leaves: &[], wheel: Default::default() };
    let mut key = |c| rich.event(&Event::Key { key: Key::Char(c), mods: Mods::CTRL, pressed: true, repeat: false }, Rect::default(), &ctx, &mut effects);
    key('a');
    let copy = key('c');
    assert_eq!(copy.clipboard.as_deref(), Some(source.as_str()));
    assert!(copy.pending.is_none() && effects.is_empty());
}

#[test]
fn fresh_tables_use_the_default_zoom_independently() {
    use crate::transcript::{Content, ContentType};
    let mut a = App::new(false);
    assert_eq!(a.settings.table_zoom, 100);
    a.settings.table_zoom = 150;
    for table in ["|A|", "|A|", "|B|"] {
        a.open_content(Content { kind: ContentType::Table, source: table.into(), files: vec![], position: 0, partial: false, pages: None }, path("/project"));
        let expanded = a.popup.as_mut().unwrap().viewer.as_mut().unwrap().content.as_mut().unwrap();
        assert_eq!((expanded.zoom, expanded.initial_zoom), (150, 150));
        expanded.zoom = 90;
        a.popup = None;
    }
}
