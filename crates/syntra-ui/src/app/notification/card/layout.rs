use super::*;

pub(super) struct Lines {
    lines: Vec<String>,
    role: Style,
    width: f32,
    height: f32,
}

impl Lines {
    fn new<B: TextBackend>(ui: &mut Ui<'_, B>, text: &str, role: Style, available: f32, limit: usize) -> Self {
        let mut lines = Vec::new();
        let mut width = 0f32;
        let mut rest = text.trim();
        while !rest.is_empty() {
            let sample = &rest[..rest.floor_char_boundary(512.min(rest.len()))];
            let line = paint::wrap_line(ui, sample, available, role).0;
            if line.is_empty() {
                break;
            }
            rest = rest[line.len()..].trim_start();
            if lines.len() + 1 >= limit && !rest.is_empty() {
                let fit = available - ui.measure("…", role);
                let prefix = paint::wrap_line(ui, line, fit, role).0;
                lines.push(format!("{prefix}…"));
                width = available;
                break;
            }
            width = width.max(ui.measure(line, role).ceil());
            lines.push(line.to_owned());
        }
        let height = lines.len() as f32 * ui.line_height(role);
        Self { lines, role, width, height }
    }

    pub(super) fn draw<B: TextBackend>(&self, ui: &mut Ui<'_, B>, r: Rect, color: Color, centered: bool) {
        let h = ui.line_height(self.role);
        let mut row = Rect::new(r.x, (r.y + (r.h - self.height) * 0.5).round(), r.w, h);
        for line in &self.lines {
            if centered {
                paint::center(ui, row, line, self.role, color);
            } else {
                ui.label(row, line, self.role, color);
            }
            row.y += h;
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Current,
    Latest,
    Environment,
}

pub(super) struct Badge {
    pub kind: Kind,
    pub area: Rect,
    pub label: Lines,
    pub inset: f32,
}

pub(super) struct Control {
    pub index: usize,
    pub area: Rect,
    pub label: Lines,
}

pub(in super::super) struct Layout {
    pub height: f32,
    pub(super) icon: Rect,
    pub(super) close: Option<Rect>,
    pub(super) title: (Rect, Lines),
    pub(super) body: Option<(Rect, Lines)>,
    pub(super) badges: Vec<Badge>,
    pub(super) arrow: Option<Rect>,
    pub(super) progress: Option<Rect>,
    pub(super) controls: Vec<Control>,
}

impl Layout {
    pub(super) fn new<B: TextBackend>(ui: &mut Ui<'_, B>, card: &Card, width: f32, theme: &NotificationTheme) -> Self {
        let pad = ui.px(theme.padding);
        let inner = (width - 2. * pad).max(1.);
        let icon = ui.px(theme.icon);
        let gap = ui.px(theme.icon_gap);
        let close = ui.px(theme.close);
        let close = card.dismiss.action(&card.id).map(|_| Rect::new(width - pad - close, pad, close, close));
        let indent = icon + gap;
        let title_width = (inner - indent - close.map_or(0., |r| r.w + gap)).max(1.);
        let limit = if matches!(card.category, Category::Message) { theme.message_lines } else { usize::MAX };
        let title = Lines::new(ui, &card.title, Style::Strong, title_width, limit);
        let first = ui.line_height(Style::Strong).max(icon).max(close.map_or(0., |r| r.h));
        let mut y = pad + first + (title.height - ui.line_height(Style::Strong)).max(0.);
        let title_y = pad + (first - ui.line_height(Style::Strong)) * 0.5;
        let mut layout =
            Self { height: 0., icon: Rect::new(pad, pad + (first - icon) * 0.5, icon, icon), close, title: (Rect::new(pad + indent, title_y, title_width, title.height), title), body: None, badges: Vec::new(), arrow: None, progress: None, controls: Vec::new() };
        if let Some(meta) = &card.metadata {
            y = layout.metadata(ui, theme, meta, Rect::new(pad, y, inner, 0.), indent);
        }
        if let Some(text) = card.body.as_deref().filter(|s| !s.trim().is_empty()) {
            y += ui.px(theme.gap);
            let body = Lines::new(ui, text, Style::Control, inner, theme.body_lines);
            let area = Rect::new(pad, y, inner, body.height);
            layout.body = Some((area, body));
            y = area.bottom();
        }
        if card.progress.is_some() {
            let bar = Rect::new(pad, y + ui.px(theme.gap), inner, ui.px(theme.progress_height));
            layout.progress = Some(bar);
            y = bar.bottom();
        }
        if !card.actions.is_empty() {
            y += ui.px(theme.button_padding);
            y = layout.footer(ui, theme, &card.actions, Rect::new(pad, y, inner, 0.));
        }
        layout.height = y + pad;
        layout
    }

    fn metadata<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, theme: &NotificationTheme, meta: &Metadata, r: Rect, indent: f32) -> f32 {
        let gap = ui.px(theme.badge_gap);
        let icon = ui.px(theme.badge_icon);
        let pad = ui.px(theme.badge_padding);
        let values = [(Kind::Current, &meta.current), (Kind::Latest, &meta.latest), (Kind::Environment, &meta.environment)];
        let mut total = 0.;
        let mut current = false;
        for (kind, value) in values {
            let Some(text) = value.as_deref().filter(|s| !s.trim().is_empty()) else { continue };
            let (left, right, role) = match kind {
                Kind::Current => (0., 0., Style::Code),
                Kind::Latest => (pad, pad, Style::Code),
                Kind::Environment => (pad + icon + gap, pad, Style::Caption),
            };
            let arrow = if current && kind == Kind::Latest { icon + gap } else { 0. };
            let label = Lines::new(ui, text, role, (r.w - left - right - arrow).max(1.), usize::MAX);
            let w = (label.width + left + right).min(r.w);
            let h = (label.height + ui.px(4.)).max(ui.px(theme.badge_height));
            total += w + arrow + if self.badges.is_empty() { 0. } else { gap };
            self.badges.push(Badge { kind, area: Rect::new(0., 0., w, h), label, inset: left });
            current |= kind == Kind::Current;
        }
        if self.badges.is_empty() {
            return r.y;
        }
        let left = if total + indent <= r.w { r.x + indent } else { r.x };
        let mut x = left;
        let mut top = r.y + gap;
        let mut bottom = top;
        for badge in &mut self.badges {
            let arrow = current && badge.kind == Kind::Latest;
            let reserved = if arrow { icon + gap } else { 0. };
            if x > left && x + badge.area.w + reserved > r.right() {
                x = left;
                top = bottom + gap;
            }
            if arrow {
                self.arrow = Some(Rect::new(x, top + (badge.area.h - icon) * 0.5, icon, icon));
                x += reserved;
            }
            badge.area.x = x;
            badge.area.y = top;
            x = badge.area.right() + gap;
            bottom = bottom.max(badge.area.bottom());
        }
        bottom
    }

    fn footer<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, theme: &NotificationTheme, actions: &[Button], r: Rect) -> f32 {
        let pad = ui.px(theme.button_padding);
        let gap = ui.px(theme.button_gap);
        for (index, action) in actions.iter().enumerate() {
            let label = Lines::new(ui, &action.label, Style::Control, (r.w - pad * 2.).max(1.), usize::MAX);
            let w = (label.width + pad * 2.).min(r.w);
            let h = (label.height + gap).max(ui.px(theme.button_height));
            self.controls.push(Control { index, area: Rect::new(0., 0., w, h), label });
        }
        self.controls.sort_by_key(|b| !matches!(actions[b.index].tone, Tone::Link));
        let is_link = |b: &Control| matches!(actions[b.index].tone, Tone::Link);
        let all_width = self.controls.iter().map(|b| b.area.w + gap).sum::<f32>() - gap;
        let mut y = r.y;
        let mut pending = self.controls.as_mut_slice();
        while let Some(first) = pending.first() {
            let links = is_link(first);
            let mut used = 0.;
            let mut count = 0;
            let mut height = 0f32;
            for b in pending.iter() {
                if count > 0 && (used + b.area.w > r.w || all_width > r.w && is_link(b) != links) {
                    break;
                }
                used += b.area.w + gap;
                height = height.max(b.area.h);
                count += 1;
            }
            let (row, rest) = pending.split_at_mut(count);
            let mut x = r.x;
            let slack = (r.w - used + gap).max(0.);
            let mut aligned = false;
            for b in row {
                if !aligned && !is_link(b) {
                    x += slack;
                    aligned = true;
                }
                b.area.x = x;
                b.area.y = y;
                x += b.area.w + gap;
            }
            pending = rest;
            y += height + gap;
        }
        y - gap
    }
}
