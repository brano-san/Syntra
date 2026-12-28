use super::*;
use syntra_core::transcript::TurnSummary;

pub(super) struct Preview {
    block: BlockId,
    start: Instant,
    fade: crate::app::Tween,
    lines: Vec<String>,
}

pub(crate) fn decimal(value: f64, ru: bool) -> String {
    let n = format!("{value:.1}");
    let n = n.strip_suffix(".0").unwrap_or(&n);
    if ru {
        n.replace('.', ",")
    } else {
        n.to_owned()
    }
}

pub(crate) fn compact(n: u64, ru: bool) -> String {
    let (base, unit) = match n {
        0..=9999 => return n.to_string(),
        10000..=999949 => (1e3, if ru { " тыс." } else { "K" }),
        999950..=999949999 => (1e6, if ru { " млн" } else { "M" }),
        _ => (1e9, if ru { " млрд" } else { "B" }),
    };
    format!("{}{unit}", decimal(n as f64 / base, ru))
}

fn lines(summary: &TurnSummary, ru: bool) -> Vec<String> {
    let mut result = vec![icons::Glyph::Metrics.label(ru).to_owned()];
    let say = |en, ru_label| if ru { ru_label } else { en };
    let ms = summary.ended_ms.saturating_sub(summary.started_ms);
    if let Some(rate) = summary.usage.and_then(TurnUsage::hit_rate) {
        result.push(format!("{} {}%", say("Cache hit", "Попадание в кеш"), decimal(rate, ru)));
    }
    if let Some(usage) = summary.usage {
        let tokens = [(say("Input", "Вход"), usage.input), (say("Output", "Выход"), usage.output), (say("Cached", "Кеш"), usage.cached_input)];
        let counts: Vec<_> = tokens.into_iter().filter_map(|(name, n)| Some(format!("{name} {}", compact(n?, ru)))).collect();
        if !counts.is_empty() {
            result.extend(counts.chunks(2).map(|pair| pair.join(" · ")));
        }
        if usage.partial {
            result.push(say("Partial data", "Неполные данные").to_owned());
        }
    }
    if result.len() == 1 {
        if let Some(model) = &summary.model {
            result.push(model.clone());
        }
        if ms >= 0 {
            result.push(format!("{} {}", say("Duration", "Длительность"), crate::duration::elapsed(ms as u64, ru)));
        }
    }
    result
}

impl Interactions {
    pub(super) fn draw_metrics<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, doc: &Document, area: Rect) {
        let hovered = ui.pointer.filter(|_| self.drag.is_none() && self.pressed.is_none()).and_then(|(x, y)| self.hits.iter().rev().find(|h| h.rect.contains(x, y))).and_then(|h| match h.action {
            Action::Metrics(block) => Some(block),
            _ => None,
        });
        if let Some(block) = hovered.filter(|b| self.metrics.as_ref().is_none_or(|m| m.block != *b)) {
            let Some(Body::Assistant { summary: Some(s), .. }) = doc.block(block).map(|b| &b.body) else { return };
            self.metrics = Some(Preview { block, start: ui.now, fade: Default::default(), lines: lines(s, ui.russian) });
        }
        let Some(preview) = &mut self.metrics else { return };
        let Some(hit) = self.hits.iter().find(|h| h.action == Action::Metrics(preview.block)) else {
            self.metrics = None;
            return;
        };
        let delay = Duration::from_millis(290).saturating_sub(ui.now.saturating_duration_since(preview.start));
        if !delay.is_zero() {
            if hovered.is_none() {
                self.metrics = None;
            } else {
                ui.wake_in(delay);
            }
            return;
        }
        let alpha = preview.fade.follow(ui, f32::from(hovered.is_some()), 125);
        if alpha == 0. {
            if hovered.is_none() {
                self.metrics = None;
            }
            return;
        }
        let k = ui.scale;
        let p = ui.palette;
        let font = TextRole::Caption;
        let pad = 10. * k;
        let line = ui.line_height(font).max(19. * k);
        let width = (preview.lines.iter().map(|s| ui.measure(s, font)).fold(0., f32::max).ceil() + pad * 2. + 2.).min(area.w);
        let height = (preview.lines.len() as f32 * line + 12. * k).min(area.h);
        let anchor = hit.rect;
        let above = anchor.y - height - 5. * k;
        let y = if above >= area.y { above } else { anchor.bottom() + 5. * k };
        let r = Rect::new((anchor.x + anchor.w * 0.5 - width * 0.5).clamp(area.x, (area.right() - width).max(area.x)), y.clamp(area.y, (area.bottom() - height).max(area.y)), width, height);
        let first = ui.gfx.dl.instances.len();
        ui.gfx.dl.shadow(r, p.shadow, 8. * k, 9. * k);
        ui.gfx.dl.round_rect(r, p.raised.alpha(255), 8. * k);
        ui.gfx.dl.outline(r, p.border, 8. * k, k);
        let text_start = ui.gfx.dl.instances.len();
        for (i, label) in preview.lines.iter().enumerate() {
            ui.label(Rect::new(r.x + pad, r.y + 6. * k + line * i as f32, (width - 2. * pad).max(0.), line), label, font, if i == 0 { p.text } else { p.secondary });
        }
        ui.gfx.dl.confine(text_start, r);
        ui.gfx.dl.fade(first, alpha);
    }
}
