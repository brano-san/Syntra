use super::*;
use crate::testing::TestText;

#[test]
fn simple_cells_match_cluster_positions() {
    let style = FontStyle::new(FontFamily::Ui, 13., false);
    for text in ["", "let x = 1;", "Ещё 42", "Syntra. Привет!"] {
        let mut shaped = ShapedText::default();
        TestText.shape(text, style, &mut shaped);
        let simple = direct_cells(text, &shaped).unwrap();
        let clustered = clustered_cells(text, &shaped);
        assert_eq!(simple.len(), clustered.len());
        for (a, b) in simple.zip(clustered) {
            assert_eq!((a.start, a.end, a.a, a.b), (b.start, b.end, b.a, b.b));
        }
    }
}

#[test]
fn complex_clusters_keep_full_layout() {
    let mut shaped = ShapedText::default();
    let style = FontStyle::new(FontFamily::Ui, 13., false);
    for text in ["e\u{301}", "אב", "👩‍🚀", "\r\n"] {
        TestText.shape(text, style, &mut shaped);
        assert!(direct_cells(text, &shaped).is_none());
    }
    TestText.shape("fi", style, &mut shaped);
    shaped.glyphs.truncate(1);
    assert!(direct_cells("fi", &shaped).is_none());
    assert_eq!(cells("fi", &shaped).len(), 2);
    TestText.shape("ab", style, &mut shaped);
    shaped.glyphs[0].advance = 0.;
    assert!(direct_cells("ab", &shaped).is_none());
    shaped.glyphs[0].advance = 2.;
    shaped.glyphs[1].cluster = 0;
    assert!(direct_cells("ab", &shaped).is_none());
}
