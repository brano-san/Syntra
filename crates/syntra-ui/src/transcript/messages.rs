use super::*;
use syntra_core::transcript::Delivery;

pub(super) fn original(doc: &Document, id: BlockId) -> CopyResult {
    match doc.block(id).map(|b| &b.body) {
        Some(Body::User { text, .. }) if !text.is_empty() => CopyResult::Ready(text.to_string()),
        Some(Body::Assistant { text, .. }) if !text.is_empty() => CopyResult::Ready(text.clone()),
        _ => CopyResult::Empty,
    }
}

pub(super) fn source(doc: &Document, from: TextPosition, to: TextPosition) -> Option<CopyResult> {
    if from.block != to.block || from.leaf != Leaf::Text || to.leaf != Leaf::Text {
        return None;
    }
    let Body::Assistant { text, .. } = &doc.block(from.block)?.body else { return None };
    Some(CopyResult::Ready(text.get(from.byte as usize..to.byte as usize)?.to_owned()))
}

pub(crate) fn stamp(ms: i64, offset: i64, ru: bool) -> (String, String) {
    let (mut time, mut full) = (String::new(), String::new());
    write_stamp(ms, offset, ru, &mut time, &mut full);
    (time, full)
}

pub(super) fn write_stamp(ms: i64, offset: i64, ru: bool, time: &mut String, full: &mut String) {
    time.clear();
    full.clear();
    let local = ms.saturating_add(offset);
    let minutes = local.div_euclid(60_000).rem_euclid(1440);
    let _ = write!(time, "{:02}:{:02}", minutes / 60, minutes % 60);
    let day = local.div_euclid(86_400_000) + 719468;
    let era = day.div_euclid(146097);
    let days = day.rem_euclid(146097);
    let y = (days - days / 1460 + days / 36524 - days / 146096) / 365;
    let doy = days - (365 * y + y / 4 - y / 100);
    let m = (5 * doy + 2) / 153;
    let d = doy - (153 * m + 2) / 5 + 1;
    let month = if m < 10 { m + 3 } else { m - 9 };
    let year = y + era * 400 + i64::from(month < 3);
    let _ = if ru { write!(full, "{d:02}.{month:02}.{year}") } else { write!(full, "{year}-{month:02}-{d:02}") };
    let sign = if offset < 0 { '-' } else { '+' };
    let delta = offset.unsigned_abs() / 60000;
    let _ = write!(full, " · {time} UTC{sign}{:02}:{:02}", delta / 60, delta % 60);
}

impl<B: TextBackend> Builder<'_, '_, '_, B> {
    pub(super) fn message_actions(&mut self) {
        let (user, resend, copy) = match &self.block.body {
            Body::User { delivery, text, steering, .. } => (true, !steering && *delivery == Delivery::Accepted && self.state.stream.is_none(), !text.is_empty()),
            Body::Assistant { complete: true, text, .. } => (false, false, !text.is_empty()),
            _ => return,
        };
        let h = self.px(28.);
        let width = (self.ui.measure("00:00", TextRole::Caption) + self.px(8.)).ceil();
        let show_time = self.block.at_ms > 0 && self.w >= width + h * 2.;
        let tools = h * (u8::from(resend) + u8::from(copy)) as f32;
        self.y += self.px(2.);
        let mut x = if user { (self.w - tools - if show_time { width } else { 0. }).max(0.) } else { 0. };
        if show_time {
            self.item(Rect::new(x, self.y, width, h), Draw::Time(self.block.at_ms), Some(Action::Timestamp(self.block.id)));
            x += width;
        }
        if copy {
            self.icon(Rect::new(x, self.y, h, h), icons::Glyph::CopyMessage, Action::CopyMessage(self.block.id));
            x += h;
        }
        if resend {
            self.icon(Rect::new(x, self.y, h, h), icons::Glyph::SendAgain, Action::Retry(self.block.id));
        }
        self.y += h;
    }
}
