#![cfg(windows)]
#[path = "../examples/gallery/app.rs"]
mod app;

#[cfg(test)]
mod tests {
    use super::app::Gallery;
    use syntra_gfx::{
        a11y::{Role, Tree},
        input::*,
        shell::*,
        text::{Gfx, TextBackend},
    };
    use std::sync::Arc;

    struct Probe {
        gallery: Gallery,
        waker: Option<Arc<dyn Waker>>,
        stage: u8,
        caret: f32,
    }

    impl Application for Probe {
        fn start(&mut self, w: Arc<dyn Waker>, cx: &mut dyn WindowCx) {
            self.waker = Some(w.clone());
            self.gallery.start(w, cx);
        }
        fn hit_area(&self, x: f32, y: f32) -> HitArea {
            self.gallery.hit_area(x, y)
        }
        fn accessibility(&mut self) -> Option<Tree> {
            self.gallery.accessibility()
        }
        fn event(&mut self, e: Event, cx: &mut dyn WindowCx) {
            if e != Event::Wake {
                self.gallery.event(e, cx);
                return;
            }
            let tree = self.gallery.accessibility().unwrap();
            let tabs: Vec<_> = tree.nodes.iter().filter(|n| n.role == Role::Tab).collect();
            let edit = tree.nodes.iter().find(|n| n.role == Role::Edit).unwrap();
            match self.stage {
                0 => {
                    let a = tabs[0].bounds;
                    let b = tabs[2].bounds;
                    let (x, y) = (b.x + 2., b.y + 3.);
                    self.gallery.event(Event::MouseDown { x: a.x + 2., y: a.y + 3., button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, cx);
                    self.gallery.event(Event::MouseMove { x, y, mods: Mods::NONE }, cx);
                    self.gallery.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE }, cx);
                }
                1 => {
                    assert_eq!(tabs.iter().filter(|n| n.parent == tabs[3].parent).count(), 3);
                    assert_eq!(tabs[1].selected, Some(true));
                    self.gallery.event(Event::A11yFocus(edit.id), cx);
                    self.gallery.event(Event::A11ySetValue { id: edit.id, value: "Тест".into() }, cx);
                    self.gallery.event(Event::Preedit(Preedit { text: "日本".into(), cursor: Some(3) }), cx);
                }
                2 => {
                    assert_eq!(edit.value.as_deref(), Some("Тест"));
                    self.gallery.event(Event::Text("日本🙂".into()), cx);
                    self.gallery.event(Event::Key { key: Key::Backspace, mods: Mods::NONE, pressed: true, repeat: false }, cx);
                }
                _ => {
                    assert_eq!(edit.value.as_deref(), Some("Тест日本"));
                    cx.quit();
                }
            }
            self.stage += 1;
            cx.request_frame();
        }
        fn frame<B: TextBackend>(&mut self, g: &mut Gfx<B>, mut info: FrameInfo) -> FrameOutcome {
            info.focused = true;
            let result = self.gallery.frame(g, info);
            if self.stage == 2 {
                self.caret = result.ime.unwrap().x;
            }
            if self.stage == 3 {
                assert!(result.ime.unwrap().x > self.caret);
            }
            self.waker.as_ref().unwrap().wake();
            result
        }
        fn stop(&mut self) {
            assert_eq!(self.stage, 4);
            self.gallery.stop();
        }
    }

    #[test]
    fn narrow_gallery_moves_tab_and_positions_ime() {
        syntra_windows::run(Probe { gallery: Gallery::new(), waker: None, stage: 0, caret: 0. }, WindowOptions { title: "Gallery test".into(), width: 860., height: 630., min_width: 860., min_height: 630., placement: None, visible: false }).unwrap();
    }
}
