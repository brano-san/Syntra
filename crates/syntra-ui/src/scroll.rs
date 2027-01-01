use crate::ui::Ui;
use std::{ops::Range, time::Instant};
use syntra_gfx::{
    input::{Mods, WheelStep},
    text::TextBackend,
};

const LINE: f32 = 22.;
const CHAR: f32 = 19.;
pub(crate) const PAGE: f32 = 0.9;
const NOTCH_RESPONSE: f64 = 36.;
const FINE_RESPONSE: f64 = 72.;
const RECOIL: f64 = 0.5;
const REST: f64 = 0.5;
const LEAD: f64 = 0.01;
const STALL: f64 = 0.05;
const ABSENCE: f64 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Feel {
    Notch,
    Fine,
    Direct,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Wheel {
    right: f32,
    down: f32,
    shift: bool,
    step: WheelStep,
    scale: f32,
    pub feel: Feel,
}

impl Wheel {
    pub fn new((dx, dy): (f32, f32), precise: bool, mods: Mods, step: WheelStep, scale: f32) -> Option<Self> {
        let finite = dx.is_finite() && dy.is_finite();
        let feel = match precise {
            true => Feel::Direct,
            false if dx.fract() != 0. || dy.fract() != 0. => Feel::Fine,
            false => Feel::Notch,
        };
        (finite && (dx != 0. || dy != 0.)).then_some(Self { right: dx, down: -dy, shift: mods.shift, step, scale, feel })
    }

    pub fn scaled(self, scale: f32) -> Self {
        Self { scale, ..self }
    }

    pub fn sideways(self) -> bool {
        self.across() != 0. && self.across().abs() >= self.down.abs()
    }

    pub fn down(self) -> f32 {
        self.down
    }

    pub fn across(self) -> f32 {
        if self.shift && self.right == 0. {
            self.down
        } else {
            self.right
        }
    }

    pub fn vertical(self, view: f32) -> f64 {
        self.travel(self.down, self.step.lines * LINE, WheelStep::default().lines * LINE, view)
    }

    pub fn horizontal(self, view: f32) -> f64 {
        self.travel(self.across(), self.step.chars * CHAR, WheelStep::default().chars * CHAR, view)
    }

    pub fn along(self, view: f32) -> f64 {
        if self.sideways() {
            self.horizontal(view)
        } else {
            self.vertical(view)
        }
    }

    fn travel(self, notches: f32, step: f32, usual: f32, view: f32) -> f64 {
        let notch = match self.feel {
            Feel::Direct if step.is_infinite() => usual * self.scale,
            Feel::Direct => step * self.scale,
            _ => (step * self.scale).min((view * PAGE).max(LINE * self.scale)),
        };
        f64::from(notches) * f64::from(notch)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Glide {
    rest: f64,
    fresh: f64,
    velocity: f64,
    response: f64,
    tick: Option<Instant>,
}

impl Glide {
    pub fn push(&mut self, delta: f64, feel: Feel) {
        if self.rest * delta < 0. {
            self.rest = 0.;
            self.fresh = 0.;
        }
        self.rest += delta;
        self.fresh += delta;
        self.response = if feel == Feel::Fine { FINE_RESPONSE } else { NOTCH_RESPONSE };
    }

    pub fn oppose(&mut self, delta: f64) -> bool {
        let against = self.rest * delta < 0.;
        if against {
            self.stop();
        }
        against
    }

    pub fn aim(&mut self, distance: f64) {
        if distance.abs() < REST {
            self.stop();
        } else if (distance - self.rest).abs() > REST {
            self.rest = distance;
            self.fresh = distance;
            self.response = NOTCH_RESPONSE;
        }
    }

    pub fn stop(&mut self) {
        *self = Self::default();
    }

    pub fn moving(&self) -> bool {
        self.rest != 0.
    }

    pub fn rest(&self) -> f64 {
        self.rest
    }

    pub fn step(&mut self, now: Instant, animate: bool, before: f64, after: f64) -> f64 {
        if !self.moving() {
            return 0.;
        }
        let elapsed = self.tick.replace(now).map(|last| now.saturating_duration_since(last).as_secs_f64());
        let dt = match elapsed {
            Some(elapsed) if elapsed > ABSENCE => {
                self.rest = self.fresh;
                self.velocity = 0.;
                LEAD
            }
            Some(elapsed) => elapsed.min(STALL),
            None => LEAD,
        };
        self.fresh = 0.;
        let target = self.rest.clamp(-before.max(0.), after.max(0.));
        let pace = self.response * target.abs();
        let forward = target.signum();
        let velocity = (self.velocity * forward).clamp(-RECOIL * pace, pace) * forward;
        let pull = self.response * target - velocity;
        let decay = (-self.response * dt).exp();
        let left = (target + pull * dt) * decay;
        if !animate || left.abs() < REST {
            self.stop();
            return target;
        }
        self.velocity = (velocity + self.response * pull * dt) * decay;
        self.rest -= target - left;
        target - left
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Scroller {
    offset: f64,
    max: f64,
    view: f64,
    glide: Glide,
}

impl Scroller {
    pub fn offset(&self) -> f32 {
        self.offset.round() as f32
    }

    pub fn max(&self) -> f32 {
        self.max as f32
    }

    pub fn view(&self) -> f32 {
        self.view as f32
    }

    pub fn moving(&self) -> bool {
        self.glide.moving()
    }

    pub fn jump(&mut self, offset: f32) {
        self.glide.stop();
        self.offset = f64::from(offset).max(0.);
    }

    pub fn halt(&mut self) {
        self.glide.stop();
    }

    pub fn carry(&mut self, offset: f32) {
        self.offset = f64::from(offset).max(0.);
    }

    pub fn jump_to_end(&mut self) {
        self.glide.stop();
        self.offset = self.max;
    }

    pub fn at_end(&self) -> bool {
        self.offset >= self.max - 0.5
    }

    pub fn reveal(&mut self, top: f32, bottom: f32) {
        let view = self.view();
        let offset = self.offset();
        let wanted = if bottom - top >= view || top < offset { top } else { offset.max(bottom - view) };
        if wanted != offset {
            self.jump(wanted);
        }
    }

    pub fn rows(&self, step: f32, count: usize) -> Range<usize> {
        let last = ((self.offset() + self.view()) / step - 0.01).ceil().max(0.) as usize;
        (self.offset() / step) as usize..last.min(count)
    }

    pub fn within(&self, row: usize, step: f32) -> usize {
        let first = (self.offset() / step).ceil() as usize;
        let last = ((self.offset() + self.view()) / step + 0.01).floor() as usize;
        row.clamp(first, last.saturating_sub(1).max(first))
    }

    pub fn nudge(&mut self, delta: f32) -> bool {
        self.push(f64::from(delta), Feel::Notch)
    }

    pub fn page(&mut self, down: bool) -> bool {
        let page = self.view() * PAGE;
        self.nudge(if down { page } else { -page })
    }

    pub fn approach(&mut self, offset: f32) {
        self.glide.aim(f64::from(offset).clamp(0., self.max) - self.offset);
    }

    pub fn wheel(&mut self, wheel: Wheel) -> bool {
        self.push(wheel.vertical(self.view()), wheel.feel)
    }

    pub fn wheel_across(&mut self, wheel: Wheel) -> bool {
        self.push(wheel.horizontal(self.view()), wheel.feel)
    }

    pub fn wheel_along(&mut self, wheel: Wheel) -> bool {
        self.push(wheel.along(self.view()), wheel.feel)
    }

    pub fn push(&mut self, delta: f64, feel: Feel) -> bool {
        let room = if delta < 0. { self.offset > 0. } else { self.offset < self.max };
        if delta == 0. || !room {
            return self.glide.oppose(delta);
        }
        if feel == Feel::Direct {
            self.glide.oppose(delta);
            self.offset = (self.offset + delta).clamp(0., self.max);
        } else {
            self.glide.push(delta, feel);
        }
        true
    }

    pub fn layout(&mut self, content: f32, view: f32) {
        self.view = f64::from(view.max(0.));
        self.max = f64::from((content - view.max(0.)).max(0.).ceil());
        self.offset = self.offset.min(self.max);
    }

    pub fn advance<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>) {
        if !self.glide.moving() {
            return;
        }
        let travel = self.glide.step(ui.now, ui.animate, self.offset, self.max - self.offset);
        self.offset = (self.offset + travel).clamp(0., self.max);
        if self.glide.moving() {
            ui.animate();
        } else {
            self.offset = self.offset.round();
        }
    }

    pub fn frame<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, content: f32, view: f32) -> f32 {
        self.layout(content, view);
        self.advance(ui);
        self.offset()
    }
}

#[cfg(test)]
mod tests;
