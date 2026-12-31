use crate::theme::Palette;
pub(crate) mod symbols;
use syntra_gfx::render::{Color, Rect};
use syntra_gfx::text::{FontFamily, FontStyle, Gfx, TextBackend};
use std::time::Instant;

pub struct Ui<'a, B: TextBackend> {
    pub reading_width: f32,
    pub activity_detail: syntra_core::records::ActivityDetail,
    pub gfx: &'a mut Gfx<B>,
    pub palette: Palette,
    pub scale: f32,
    pub text_scale: f32,
    pub now: Instant,
    pub now_ms: i64,
    pub pointer: Option<(f32, f32)>,
    pub russian: bool,
    pub animate: bool,
    pub next_frame: Option<std::time::Duration>,
}

pub(crate) struct PromptRail {
    pub inset: f32,
    pub length: f32,
    pub gap: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TextRole {
    Prose,
    Strong,
    Heading(u8),
    Control,
    Caption,
    Code,
    Greeting,
}

impl TextRole {
    pub fn size(self) -> f32 {
        match self {
            Self::Prose | Self::Strong => 15.0,
            Self::Heading(0) => 20.,
            Self::Heading(1) => 19.0,
            Self::Heading(2) => 17.0,
            Self::Heading(_) => 15.5,
            Self::Control => 13.5,
            Self::Caption => 12.5,
            Self::Code => 13.0,
            Self::Greeting => 30.0,
        }
    }

    pub fn line(self) -> f32 {
        match self {
            Self::Prose | Self::Strong => 23.0,
            Self::Heading(0) => 28.,
            Self::Heading(1) => 27.0,
            Self::Heading(2) => 25.0,
            Self::Heading(_) => 23.0,
            Self::Control => 20.0,
            Self::Caption => 18.0,
            Self::Code => 19.0,
            Self::Greeting => 42.0,
        }
    }
}

impl<B: TextBackend> Ui<'_, B> {
    pub fn px(&self, logical: f32) -> f32 {
        (logical * self.scale).round()
    }

    pub fn style(&self, role: TextRole) -> FontStyle {
        let family = match role {
            TextRole::Prose | TextRole::Strong if self.palette.reading_font == 1 => FontFamily::Serif,
            TextRole::Prose | TextRole::Strong if self.palette.reading_font == 2 => FontFamily::Mono,
            TextRole::Prose | TextRole::Strong if self.palette.reading_font == 3 => FontFamily::Reading,
            TextRole::Code => FontFamily::Mono,
            TextRole::Greeting => FontFamily::Serif,
            _ => FontFamily::Ui,
        };
        FontStyle::new(family, role.size() * self.text_scale * self.scale, matches!(role, TextRole::Strong | TextRole::Heading(_)))
    }

    pub fn line_height(&self, role: TextRole) -> f32 {
        let extra = if matches!(role, TextRole::Prose | TextRole::Strong) { self.palette.line_height.min(3) as f32 } else { 0. };
        self.px((role.line() + extra) * self.text_scale)
    }

    pub fn label(&mut self, area: Rect, text: &str, role: TextRole, color: Color) -> f32 {
        let style = self.style(role);
        let metrics = self.gfx.metrics(style);
        let baseline = area.y + (area.h + metrics.ascent - metrics.descent) / 2.0;
        self.gfx.text(area.x, baseline.round(), &syntra_core::phrase::pick(text, self.russian), style, color, area.w.max(0.0))
    }

    pub fn measure(&mut self, text: &str, role: TextRole) -> f32 {
        let style = self.style(role);
        self.gfx.measure(&syntra_core::phrase::pick(text, self.russian), style)
    }

    pub fn hovered(&self, area: Rect) -> bool {
        self.pointer.is_some_and(|(x, y)| area.contains(x, y))
    }

    pub fn say<'t>(&self, english: &'t str, russian: &'t str) -> &'t str {
        if self.russian {
            russian
        } else {
            english
        }
    }

    pub fn animate(&mut self) {
        self.wake_in(std::time::Duration::ZERO);
    }

    pub(crate) fn prompt_rail(&self, area: Rect) -> PromptRail {
        let k = self.scale;
        let narrow = ((area.w / k - 400.) / 80.).clamp(0., 1.);
        let wide = ((area.w / k - 480.) / 120.).clamp(0., 1.);
        PromptRail { inset: (7. + 7. * wide) * k, length: (13. + 2. * narrow + 9. * wide) * k, gap: (6. + 10. * wide) * k }
    }

    pub(crate) fn reading_column(&self, area: Rect) -> Rect {
        let rail = self.prompt_rail(area);
        let left = rail.inset + rail.length;
        let right = 6. * self.scale;
        let usable = (area.w - left - right).max(1.);
        let width = (usable - 2. * rail.gap).clamp(1., self.reading_width * self.scale);
        Rect::new((area.x + left + (usable - width) * 0.5).round(), area.y, width, area.h)
    }

    pub fn wake_in(&mut self, delay: std::time::Duration) {
        self.next_frame = Some(self.next_frame.map_or(delay, |known| known.min(delay)));
    }
}
