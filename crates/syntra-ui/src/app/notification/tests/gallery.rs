use super::*;
use syntra_gfx::shell::{Application, Waker};
use syntra_windows::Offscreen;

struct Gallery(App);

impl Application for Gallery {
    fn start(&mut self, _: Arc<dyn Waker>, _: &mut dyn WindowCx) {}
    fn stop(&mut self) {}
    fn event(&mut self, event: Event, cx: &mut dyn WindowCx) {
        self.0.event(event, cx)
    }
    fn hit_area(&self, x: f32, y: f32) -> HitArea {
        self.0.hit_area(x, y)
    }
    fn accessibility(&mut self) -> Option<Tree> {
        self.0.accessibility()
    }
    fn frame<B: TextBackend>(&mut self, gfx: &mut Gfx<B>, info: FrameInfo) -> FrameOutcome {
        gfx.supports_transparency = true;
        self.0.frame(gfx, info)
    }
}

#[test]
#[ignore = "Windows notification gallery"]
fn notification_gallery() {
    let dir = std::env::var_os("SYNTRA_SHOTS").map(std::path::PathBuf::from);
    if let Some(dir) = &dir {
        std::fs::create_dir_all(dir).unwrap();
    }
    type Case = (&'static str, u32, u32, f32, bool, bool, bool, &'static [usize]);
    let cases: &[Case] = &[
        ("after", 1120, 770, 1., true, true, false, &[0]),
        ("updates", 1090, 1160, 1., true, true, false, &[0, 1, 2, 3]),
        ("messages", 960, 1100, 1., false, false, false, &[8, 9, 10, 11, 12, 13]),
        ("narrow", 364, 930, 1.5, true, true, false, &[5, 0]),
        ("ready", 900, 1060, 1.25, false, false, false, &[4, 6, 3]),
        ("transparent", 740, 1000, 2., true, true, true, &[2, 7, 10]),
    ];
    for &(file, w, h, dpi, ru, dark, transparent, items) in cases {
        let (w, h) = ((w as f32 * dpi) as u32, (h as f32 * dpi) as u32);
        let mut screen = Offscreen::new(w, h, dpi, false).unwrap();
        let mut app = if file == "after" { App::new(ru) } else { scene(1) };
        while !app.queue.is_empty() {
            app.drain();
        }
        app.settings.language = if ru { Language::Russian } else { Language::English };
        app.settings.theme = if dark { ThemeChoice::Dark } else { ThemeChoice::Light };
        app.settings.reduce_motion = true;
        app.settings.appearance.transparent = transparent;
        app.settings.sidebar_open = w as f32 / dpi > 700.;
        let cards = samples(ru);
        app.notification_host.samples = items.iter().map(|&i| cards[i].clone()).collect();
        let mut gallery = Gallery(app);
        let frame = screen.shot(&mut gallery).unwrap();
        if let Some(dir) = &dir {
            let png = std::fs::File::create(dir.join(format!("{file}.png"))).unwrap();
            let mut encoder = png::Encoder::new(png, w, h);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.write_header().unwrap().write_image_data(&frame.rgba).unwrap();
        }
        let tree = gallery.accessibility().unwrap();
        let mut bottom = h as f32;
        for &i in items {
            let alert = tree.nodes.iter().find(|n| n.role == Role::Alert && n.name == cards[i].title).unwrap_or_else(|| panic!("{file}: {}", cards[i].title));
            let r = alert.bounds;
            assert!(r.x >= 12. * dpi - 1. && r.right() <= w as f32 - 12. * dpi + 1. && r.y >= 12. * dpi - 1. && r.bottom() <= bottom, "{file} {r:?}");
            bottom = r.y;
        }
    }
}
