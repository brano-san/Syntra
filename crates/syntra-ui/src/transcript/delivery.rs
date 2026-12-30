use super::*;
use syntra_core::ids::NativeId;
use syntra_gfx::render::Instance;

const MAX_EXCERPT: usize = 2048;

pub(crate) struct Flight {
    pub message: NativeId,
    pub queued: bool,
    revision: u64,
    source: Rect,
    start: Instant,
    captured: bool,
    excerpt: Vec<Instance>,
    pub target: Option<(Range<usize>, Rect)>,
}

fn ease(time: f32) -> f32 {
    if time <= 0. || time >= 1. {
        return time.clamp(0., 1.);
    }
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..18 {
        let t = (lo + hi) * 0.5;
        let x = t * (0.66 + t * (-0.24 + 0.58 * t));
        if x < time {
            lo = t;
        } else {
            hi = t;
        }
    }
    1. - (1. - (lo + hi) * 0.5_f32).powi(3)
}

fn text_opacity(t: f32, moving_excerpt: bool) -> (f32, f32) {
    if !moving_excerpt {
        (0., t)
    } else if t < 0.65 {
        (1., 0.)
    } else {
        (0., 1.)
    }
}

impl Flight {
    pub(super) fn new(message: NativeId, revision: u64, source: Rect, queued: bool) -> Self {
        Self { message, queued, revision, source, start: Instant::now(), captured: false, excerpt: Vec::new(), target: None }
    }

    pub(super) fn bytes(&self) -> usize {
        self.excerpt.capacity() * size_of::<Instance>()
    }

    pub(crate) fn capture(&mut self, revision: u64, text: &[Instance], now: Instant) {
        if self.captured {
            return;
        }
        self.captured = true;
        self.start = now;
        if self.revision == revision {
            self.excerpt.extend(text.iter().filter(|i| i.texture_id().is_none()).take(MAX_EXCERPT));
        }
    }

    pub(crate) fn progress(&self, now: Instant, motion: bool) -> f32 {
        let elapsed = now.saturating_duration_since(self.start).as_secs_f32();
        if motion {
            ease(elapsed / 0.3)
        } else {
            (elapsed / 0.08).min(1.)
        }
    }

    pub(crate) fn show<B: TextBackend>(&self, ui: &mut Ui<'_, B>, range: Range<usize>, target: Rect) {
        if range.is_empty() || range.end > ui.gfx.dl.instances.len() || ui.gfx.atlas_reset || !self.captured {
            return;
        }
        let t = self.progress(ui.now, ui.animate);
        if t >= 1. {
            return;
        }
        ui.animate();
        let delta = if ui.animate { (target.x - self.source.x, target.y - self.source.y) } else { (0., 0.) };
        let draw = &mut ui.gfx.dl;
        draw.shift_range(range.clone(), (delta.0 * (t - 1.)).round(), (delta.1 * (t - 1.)).round());
        let (source_alpha, target_alpha) = text_opacity(t, !self.excerpt.is_empty() && ui.animate);
        if !self.queued {
            draw.fade_range(range.start..range.start + 1, t);
            draw.fade_range(range.start + 1..range.end, target_alpha);
        } else {
            draw.fade_range(range, target_alpha);
        }
        if source_alpha > 0. {
            let from = draw.instances.len();
            draw.instances.extend_from_slice(&self.excerpt);
            draw.shift(from, (delta.0 * t).round(), (delta.1 * t).round());
        }
    }
}

#[cfg(test)]
mod tests;
