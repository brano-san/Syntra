use super::*;
use crate::transcript::icons::Glyph;

pub(crate) struct Badge {
    label: Option<L>,
    from: Color,
    shown: Color,
    since: Option<Instant>,
    pub(in crate::app) last: Instant,
}

impl Badge {
    pub(in crate::app) fn new(now: Instant, label: Option<L>) -> Self {
        Self { label, from: Color::default(), shown: Color::default(), since: None, last: now }
    }

    pub(in crate::app) fn update<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, label: Option<L>, color: Color) -> Color {
        self.last = ui.now;
        if self.label != label {
            self.label = label;
            self.from = self.shown;
            self.since = (label != Some(L::ChatFailed)).then_some(ui.now);
        }
        let mut next = color;
        if let Some(start) = self.since {
            let t = ui.now.saturating_duration_since(start).as_secs_f32() / 0.165;
            if ui.animate && t < 1. {
                let t = 1. - (1. - t).powi(3);
                let a = (self.from.0 >> 24) as f32;
                let b = (color.0 >> 24) as f32;
                let rgb = if a == 0. {
                    color
                } else if b == 0. {
                    self.from
                } else {
                    mix(self.from, color, t)
                };
                next = rgb.alpha((a + (b - a) * t).round() as u8);
                ui.animate();
            } else {
                self.since = None;
            }
        }
        self.shown = next;
        next
    }
}

#[derive(Clone)]
struct OperationLine {
    label: String,
    icon: Option<Glyph>,
    state: L,
    active: bool,
}

impl OperationLine {
    fn new(chat: &Chat, l: Lang) -> Self {
        let state = chat.work_state();
        let mut active = false;
        let mut icon = None;
        let label = match state {
            L::Running => {
                let stopping = chat.status.turn.as_ref().is_some_and(|t| t.interrupting);
                let op = chat.operation.as_ref().filter(|_| chat.status.turn.is_some() && !stopping);
                active = !stopping && !op.is_some_and(|o| o.waiting());
                icon = op.and_then(|o| o.icon());
                chat.work_operation(l).unwrap_or_else(|| {
                    let agents = chat.workers.active().agents;
                    if agents > 0 {
                        l.count(WorkerKind::Agent, agents)
                    } else {
                        format!("{} · {}", chat.meta.provider.label(), l.target(&chat.meta.root.target))
                    }
                })
            }
            L::NeedsPermission => {
                icon = Some(Glyph::Shield);
                if l.0 { "Ожидает разрешения" } else { "Waiting for approval" }.into()
            }
            L::NeedsReply => if l.0 { "Требуется ответ" } else { "Reply needed" }.into(),
            L::ChatFinished if chat.work_result == Some(syntra_core::records::WorkResult::Stopped) => if l.0 { "Работа остановлена" } else { "Work stopped" }.into(),
            L::ChatFinished => if l.0 { "Работа завершена" } else { "Work complete" }.into(),
            L::ChatFailed => chat.failure_label(l).unwrap_or_else(|| l.t(state).into()),
            _ => l.t(state).into(),
        };
        Self { label, icon, state, active }
    }

    fn draw<B: TextBackend>(&self, ui: &mut Ui<'_, B>, mut r: Rect, phase: f32, alpha: f32) {
        let p = ui.palette;
        let color = match self.state {
            L::NeedsPermission | L::NeedsReply => paint::tinted_text(p, p.amber),
            L::ChatFailed => paint::tinted_text(p, p.red),
            _ => p.secondary,
        };
        let first = ui.gfx.dl.instances.len();
        if let Some(icon) = self.icon {
            icon.draw(ui, Rect { w: 16. * ui.scale, ..r }, color, false);
            r.x += 21. * ui.scale;
            r.w = (r.w - 21. * ui.scale).max(0.);
        }
        let text = ui.gfx.dl.instances.len();
        let width = ui.label(r, &self.label, Style::Caption, color).min(r.w);
        if self.active && ui.animate && width > 0. {
            sweep(ui, text, r.x, width, phase, color, 1.0);
        }
        if alpha < 1. {
            ui.gfx.dl.fade(first, alpha);
        }
    }
}

#[derive(Default)]
pub(crate) struct Card {
    shown: Option<OperationLine>,
    pending: Option<(String, Instant)>,
    previous: Option<(OperationLine, Instant)>,
}

impl Card {
    pub(in crate::app) fn draw<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, chat: &Chat, r: Rect, epoch: Instant) {
        let next = OperationLine::new(chat, Lang(ui.russian));
        let shown = self.shown.get_or_insert_with(|| next.clone());
        if shown.label != next.label || shown.state != next.state || shown.active != next.active {
            if shown.active && next.active && ui.animate {
                let delay = Duration::from_millis(170);
                if self.pending.as_ref().is_none_or(|(label, _)| label != &next.label) {
                    self.pending = Some((next.label.clone(), ui.now));
                }
                if let Some((_, since)) = &self.pending {
                    let elapsed = ui.now.saturating_duration_since(*since);
                    if elapsed >= delay {
                        self.pending = None;
                    } else {
                        ui.wake_in(delay - elapsed);
                    }
                }
            } else {
                self.pending = None;
            }
            if self.pending.is_none() {
                let animate = ui.animate && shown.active && next.active;
                let old = std::mem::replace(shown, next);
                self.previous = animate.then_some((old, ui.now));
            }
        } else {
            self.pending = None;
        }
        let phase = phase(epoch, ui.now, chat.meta.id);
        let mut alpha = 1.;
        if let Some((old, start)) = &self.previous {
            let t = ui.now.saturating_duration_since(*start).as_secs_f32() / 0.15;
            if ui.animate && t < 1. {
                alpha = t * t * (3. - 2. * t);
                old.draw(ui, r, phase, 1. - alpha);
                ui.animate();
            } else {
                self.previous = None;
            }
        }
        shown.draw(ui, r, phase, alpha);
    }
}

pub(super) fn phase(epoch: Instant, now: Instant, id: SessionId) -> f32 {
    let elapsed = now.saturating_duration_since(epoch).as_secs_f64();
    ((elapsed + (id.0.wrapping_mul(47) % 127) as f64 / 99.) % 2.1) as f32
}

pub(super) fn sweep<B: TextBackend>(ui: &mut Ui<'_, B>, first: usize, left: f32, width: f32, t: f32, base: Color, strength: f32) {
    if t >= 1.8 {
        ui.wake_in(Duration::from_secs_f32((2.1 - t).max(0.01)));
        return;
    }
    let half = (width * 0.24).max(12. * ui.scale);
    let pos = left - half + (width + 2. * half) * t / 1.8;
    for glyph in &mut ui.gfx.dl.instances[first..] {
        if matches!(glyph.kind, kind::GLYPH | kind::LCD_GLYPH) {
            let x = glyph.rect[0] + glyph.rect[2] * 0.5;
            let v = (1. - (x - pos).abs() / half).clamp(0., 1.);
            glyph.color = mix(base, ui.palette.glow, v * v * (3. - 2. * v) * strength).0;
        }
    }
    ui.animate();
}
