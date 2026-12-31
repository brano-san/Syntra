use super::*;

pub const BLUE: [u8; 4] = [0, 0, 255, 255];
pub const PINK: [u8; 4] = [255, 0, 255, 255];

pub fn assign(s: &mut Stage, shop: &Workshop, project: &str, name: &str, bytes: &[u8]) {
    let path = shop.0.join(name);
    std::fs::write(&path, bytes).unwrap();
    let at = center(s.node(Role::TreeItem, project).bounds);
    s.press(at, MouseButton::Right);
    s.release(at, MouseButton::Right);
    s.click(Role::MenuItem, "Choose icon");
    s.pick(vec![path]);
}

pub fn icons(s: &mut Stage, project: &str, tab: &str, color: [u8; 4]) -> bool {
    let side = s.node(Role::TreeItem, project).bounds;
    let tab = s.node(Role::Tab, tab).bounds;
    let frame = s.pixels();
    s.sample(&frame, side.x + 16., side.y + side.h * 0.5) == color && s.sample(&frame, tab.x + 18., tab.y + 17.) == color
}

pub fn wait_icon(s: &mut Stage, project: &str, tab: &str, color: [u8; 4]) {
    let deadline = Instant::now() + PATIENCE;
    while !icons(s, project, tab, color) {
        assert!(Instant::now() < deadline, "{project} sidebar and tab icon");
        s.step(Duration::from_millis(25));
    }
}

pub fn pair(s: &mut Stage, shop: &Workshop) {
    s.say(0, "text one");
    s.answer("one");
    let mut data = Vec::new();
    png(&mut data, 16, 16, &BLUE.repeat(256));
    let mut ico = b"\0\0\x01\0\x01\0\x10\x10\0\0\x01\0\x20\0".to_vec();
    ico.extend_from_slice(&(data.len() as u32).to_le_bytes());
    ico.extend_from_slice(&22u32.to_le_bytes());
    ico.extend(data);
    assign(s, shop, "Orchard", "blue.ico", &ico);
    wait_icon(s, "Orchard", "text one", BLUE);
    s.ctrl('t');
    shop.add(s, "Meadow");
    s.say(0, "text two");
    s.answer("two");
    assign(s, shop, "Meadow", "blue.ico", &ico);
    wait_icon(s, "Meadow", "text two", BLUE);
    let mut pink = Vec::new();
    png(&mut pink, 16, 16, &PINK.repeat(256));
    assign(s, shop, "Meadow", "pink.png", &pink);
    wait_icon(s, "Meadow", "text two", PINK);
}
