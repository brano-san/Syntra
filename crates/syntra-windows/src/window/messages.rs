use super::*;
use windows::Win32::UI::Input::{GetCurrentInputMessageSource, IMDT_TOUCHPAD, INPUT_MESSAGE_SOURCE};
use windows::Win32::UI::Input::Ime::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use syntra_gfx::render::Rect;
fn mods() -> Mods {
    // SAFETY: Keyboard state is read on the window thread for a system virtual key.
    let down = |vk: VIRTUAL_KEY| unsafe { GetKeyState(vk.0 as i32) } < 0;
    Mods { ctrl: down(VK_CONTROL), shift: down(VK_SHIFT), alt: down(VK_MENU) }
}

fn from_touchpad() -> bool {
    let mut source = INPUT_MESSAGE_SOURCE::default();
    // SAFETY: The query writes one local structure describing the message being handled.
    unsafe { GetCurrentInputMessageSource(&mut source) }.is_ok() && source.deviceType == IMDT_TOUCHPAD
}

pub(super) fn map_key(vk: u16) -> Key {
    let vk = VIRTUAL_KEY(vk);
    match vk {
        VK_UP => Key::Up,
        VK_DOWN => Key::Down,
        VK_LEFT => Key::Left,
        VK_RIGHT => Key::Right,
        VK_PRIOR => Key::PageUp,
        VK_NEXT => Key::PageDown,
        VK_HOME => Key::Home,
        VK_END => Key::End,
        VK_RETURN => Key::Enter,
        VK_ESCAPE => Key::Escape,
        VK_BACK => Key::Backspace,
        VK_DELETE => Key::Delete,
        VK_INSERT => Key::Insert,
        VK_TAB => Key::Tab,
        VK_SPACE => Key::Space,

        VK_APPS => Key::Apps,
        VK_OEM_3 => Key::Char('`'),
        VK_OEM_COMMA => Key::Char(','),
        VK_OEM_PERIOD => Key::Char('.'),
        VK_OEM_PLUS => Key::Char('='),
        VK_OEM_MINUS => Key::Char('-'),
        VK_OEM_5 | VK_OEM_102 => Key::Char('\\'),
        VK_OEM_2 => Key::Char('/'),

        _ if (VK_F1.0..=VK_F24.0).contains(&vk.0) => Key::F((vk.0 - VK_F1.0 + 1) as u8),
        _ if (VK_NUMPAD0.0..=VK_NUMPAD9.0).contains(&vk.0) => Key::Char((b'0' + (vk.0 - VK_NUMPAD0.0) as u8) as char),
        _ if (b'A' as u16..=b'Z' as u16).contains(&vk.0) || (b'0' as u16..=b'9' as u16).contains(&vk.0) => Key::Char(vk.0 as u8 as char),
        _ => Key::Other,
    }
}

unsafe fn composition(hwnd: HWND, kind: IME_COMPOSITION_STRING) -> Preedit {
    let himc = ImmGetContext(hwnd);
    if himc.is_invalid() {
        return Preedit::default();
    }
    let bytes = ImmGetCompositionStringW(himc, kind, None, 0);
    let mut units = vec![0u16; usize::try_from(bytes).unwrap_or(0).min(1 << 20) / 2];
    let got = if units.is_empty() { 0 } else { ImmGetCompositionStringW(himc, kind, Some(units.as_mut_ptr() as _), (units.len() * 2) as u32) };
    units.truncate(usize::try_from(got).unwrap_or(0) / 2);
    let cursor = ImmGetCompositionStringW(himc, GCS_CURSORPOS, None, 0);
    let _ = ImmReleaseContext(hwnd, himc);
    preedit_from_utf16(&units, cursor)
}

pub(super) fn third_press(previous: (u32, f32, f32), current: (u32, f32, f32), interval: u32, bounds: (i32, i32)) -> bool {
    current.0.wrapping_sub(previous.0) <= interval && (current.1 - previous.1).abs() * 2. <= bounds.0 as f32 && (current.2 - previous.2).abs() * 2. <= bounds.1 as f32
}

fn navigation_press(previous: &Cell<Option<(MouseButton, bool, u32)>>, button: MouseButton, command: bool, time: u32) -> bool {
    if previous.take().is_some_and(|(key, source, stamp)| key == button && source != command && time.wrapping_sub(stamp) <= 64) {
        return false;
    }
    previous.set(Some((button, command, time)));
    true
}

fn mouse_button(msg: u32, wp: WPARAM) -> Option<MouseButton> {
    match msg {
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP => Some(MouseButton::Left),
        WM_RBUTTONDOWN | WM_RBUTTONDBLCLK | WM_RBUTTONUP => Some(MouseButton::Right),
        WM_MBUTTONDOWN | WM_MBUTTONDBLCLK | WM_MBUTTONUP => Some(MouseButton::Middle),
        WM_XBUTTONDOWN | WM_XBUTTONDBLCLK | WM_XBUTTONUP => Some(if (wp.0 >> 16) & 0xFFFF == XBUTTON1 as usize { MouseButton::Back } else { MouseButton::Forward }),
        _ => None,
    }
}

fn input_char(pending: &Cell<Option<u16>>, unit: u16) -> Option<char> {
    let high = pending.take();
    match unit {
        0xD800..=0xDBFF => {
            pending.set(Some(unit));
            None
        }
        0xDC00..=0xDFFF => char::decode_utf16([high?, unit]).next()?.ok(),
        _ => char::from_u32(unit as u32),
    }
}

fn preedit_from_utf16(units: &[u16], cursor: i32) -> Preedit {
    let text = String::from_utf16_lossy(units);
    let cursor = usize::try_from(cursor).ok().filter(|&i| i <= units.len()).map(|i| {
        let mut i = i;
        if i > 0 && i < units.len() && (0xdc00..=0xdfff).contains(&units[i]) {
            i -= 1;
        }
        String::from_utf16_lossy(&units[..i]).len()
    });
    Preedit { text, cursor }
}
pub(super) unsafe fn position(hwnd: HWND, a: Rect) {
    let himc = ImmGetContext(hwnd);
    if himc.is_invalid() {
        return;
    }
    let cf = COMPOSITIONFORM { dwStyle: CFS_POINT, ptCurrentPos: POINT { x: a.x as i32, y: a.y as i32 }, ..Default::default() };
    let _ = ImmSetCompositionWindow(himc, &cf);
    let area = RECT { left: a.x as i32, top: a.y as i32, right: a.right() as i32, bottom: a.bottom() as i32 };
    let cand = CANDIDATEFORM { dwIndex: 0, dwStyle: CFS_EXCLUDE, ptCurrentPos: POINT { x: a.x as i32, y: a.bottom() as i32 }, rcArea: area };
    let _ = ImmSetCandidateWindow(himc, &cand);
    let _ = ImmReleaseContext(hwnd, himc);
}

pub(super) unsafe fn handle(s: &Shared, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    let client_xy = || {
        let p = lparam_point(lp);
        (p.x as f32, p.y as f32)
    };
    let screen_xy = || {
        let mut p = lparam_point(lp);
        let _ = ScreenToClient(hwnd, &mut p);
        (p.x as f32, p.y as f32)
    };

    match msg {
        WM_APPCOMMAND => {
            let code = (lp.0 >> 16) as u32 & 0xFFFF;
            let button = match code & 0xFFF {
                1 => MouseButton::Back,
                2 => MouseButton::Forward,
                _ => return None,
            };
            if navigation_press(&s.navigation, button, true, GetMessageTime() as u32) {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let _ = ScreenToClient(hwnd, &mut pt);
                let (x, y) = (pt.x as f32, pt.y as f32);
                s.send(Event::MouseDown { x, y, button, clicks: 1, mods: mods() });
                s.send(Event::MouseUp { x, y, button, mods: mods() });
            }
            return Some(LRESULT(1));
        }
        WM_MOUSEMOVE | WM_NCMOUSEMOVE => {
            let nc = msg == WM_NCMOUSEMOVE;
            let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: if nc { TME_LEAVE | TME_NONCLIENT } else { TME_LEAVE }, hwndTrack: hwnd, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut t);
            let (x, y) = if nc { screen_xy() } else { client_xy() };
            s.send(Event::MouseMove { x, y, mods: mods() });
            if nc {
                return None;
            }
        }
        WM_MOUSELEAVE | WM_NCMOUSELEAVE => s.send(Event::MouseLeave),
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let (x, y) = screen_xy();
            let delta = (wp.0 >> 16) as i16 as f32 / WHEEL_DELTA as f32;
            let (dx, dy) = if msg == WM_MOUSEWHEEL { (0., delta) } else { (delta, 0.) };
            s.send(Event::Wheel { x, y, dx, dy, precise: from_touchpad(), mods: mods() });
        }
        WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP => {
            let vk = wp.0 as u16;
            if matches!(VIRTUAL_KEY(vk), VK_BROWSER_BACK | VK_BROWSER_FORWARD) || matches!(msg, WM_SYSKEYDOWN | WM_SYSKEYUP) && matches!(VIRTUAL_KEY(vk), VK_F4 | VK_SPACE) {
                return None;
            }
            let pressed = matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN);
            s.send(Event::Key { key: map_key(vk), mods: mods(), pressed, repeat: pressed && lp.0 & (1 << 30) != 0 });
        }
        WM_CHAR => {
            if let Some(ch) = input_char(&s.surrogate, wp.0 as u16).filter(|c| !c.is_control()) {
                s.send(Event::Text(ch.to_string()));
            }
        }
        WM_SYSCHAR if wp.0 != ' ' as usize => {}
        WM_IME_SETCONTEXT => return Some(DefWindowProcW(hwnd, msg, wp, LPARAM(lp.0 & !(ISC_SHOWUICOMPOSITIONWINDOW as isize)))),
        WM_IME_STARTCOMPOSITION => {
            s.send(Event::CompositionStart);
            if let Some(a) = s.ime.get() {
                position(hwnd, a);
            }
        }
        WM_IME_COMPOSITION => {
            let flags = lp.0 as u32;
            if flags & GCS_RESULTSTR.0 != 0 {
                let text = composition(hwnd, GCS_RESULTSTR).text;
                s.send(Event::Preedit(Preedit::default()));
                if !text.is_empty() {
                    s.send(Event::Commit(text));
                }
            }
            if flags & (GCS_COMPSTR.0 | GCS_CURSORPOS.0) != 0 {
                s.send(Event::Preedit(composition(hwnd, GCS_COMPSTR)));
            }
        }
        WM_IME_ENDCOMPOSITION => s.send(Event::Preedit(Preedit::default())),
        _ => {
            let button = mouse_button(msg, wp)?;
            let (x, y) = client_xy();
            if matches!(msg, WM_XBUTTONDOWN | WM_XBUTTONDBLCLK) && !navigation_press(&s.navigation, button, false, GetMessageTime() as u32) {
                return Some(LRESULT(1));
            }
            if matches!(msg, WM_LBUTTONUP | WM_MBUTTONUP | WM_RBUTTONUP | WM_XBUTTONUP) {
                s.send(Event::MouseUp { x, y, button, mods: mods() });
                if wp.0 & 0x73 == 0 && !s.native_pointer_active() && GetCapture() == hwnd {
                    s.releasing_middle.set(button == MouseButton::Middle);
                    let _ = ReleaseCapture();
                    s.releasing_middle.set(false);
                }
            } else {
                let previous = s.double_press.take();
                let clicks = match msg {
                    WM_LBUTTONDBLCLK => {
                        s.double_press.set(Some((GetMessageTime() as u32, x, y)));
                        2
                    }
                    WM_LBUTTONDOWN if previous.is_some_and(|p| third_press(p, (GetMessageTime() as u32, x, y), GetDoubleClickTime(), (GetSystemMetrics(SM_CXDOUBLECLK), GetSystemMetrics(SM_CYDOUBLECLK)))) => 3,
                    WM_MBUTTONDBLCLK | WM_RBUTTONDBLCLK | WM_XBUTTONDBLCLK => 2,
                    _ => 1,
                };
                if !s.native_pointer_active() && GetCapture() != hwnd {
                    SetCapture(hwnd);
                }
                s.send(Event::MouseDown { x, y, button, clicks, mods: mods() });
            }
            return Some(LRESULT(isize::from(matches!(button, MouseButton::Back | MouseButton::Forward))));
        }
    }
    Some(LRESULT(0))
}

#[cfg(test)]
mod tests;
