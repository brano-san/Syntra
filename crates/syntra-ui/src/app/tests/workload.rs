use super::*;
use syntra_gfx::text::{FontMetrics, FontStyle, GlyphBitmap, GlyphKey, ShapedText, TextBackend};
use std::cell::Cell;
use std::rc::Rc;

struct Counting(Rc<Cell<usize>>);

impl TextBackend for Counting {
    fn shape(&mut self, text: &str, style: FontStyle, out: &mut ShapedText) {
        self.0.set(self.0.get() + text.len());
        TestText.shape(text, style, out);
    }
    fn rasterize(&mut self, key: GlyphKey, out: &mut GlyphBitmap) -> bool {
        TestText.rasterize(key, out)
    }
    fn metrics(&mut self, style: FontStyle) -> FontMetrics {
        TestText.metrics(style)
    }
}

#[test]
fn typing_into_a_long_draft_shapes_only_the_changed_words() {
    let shaped = Rc::new(Cell::new(0));
    for size in [4_000, 30_000, 200_000] {
        let mut a = scene(1);
        let mut cx = Window::default();
        let mut gfx = Gfx::new(Counting(shaped.clone()), 1024);
        let line = "Check the release notes and compare every package before publishing.\n";
        let id = a.current().unwrap();
        a.chats.get_mut(&id).unwrap().editor.insert(&line.repeat(size / line.len()), false);
        key(&mut a, &mut cx, Key::Char('l'), Mods::CTRL);
        for _ in 0..4 {
            a.frame(&mut gfx, info(1280., 720.));
        }
        shaped.set(0);
        a.frame(&mut gfx, info(1280., 720.));
        assert_eq!(shaped.get(), 0, "an unchanged {size}-byte draft was shaped again");
        for letter in ["q", "u", "i", "c", "k"] {
            shaped.set(0);
            a.event(Event::Text(letter.into()), &mut cx);
            a.frame(&mut gfx, info(1280., 720.));
            assert!(shaped.get() <= 512, "{} bytes shaped for one letter in a {size}-byte draft", shaped.get());
        }
    }
}
