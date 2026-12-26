use super::*;

#[derive(Clone, Copy)]
pub(crate) enum Glyph {
    Copy,
    CopyMessage,
    SendAgain,
    CopyPath,
    CopyDiff,
    Open,
    Menu,
    Document,
    Source,
    Shield,
    ZoomIn,
    ZoomOut,
    Numbers,
    Wrap,
}

impl Glyph {
    pub fn label(self, russian: bool) -> &'static str {
        let (en, ru) = match self {
            Self::Copy => ("Copy", "Копировать"),
            Self::CopyMessage => ("Copy message", "Копировать сообщение"),
            Self::SendAgain => ("Send again", "Отправить снова"),
            Self::CopyPath => ("Copy path", "Копировать путь"),
            Self::CopyDiff => ("Copy diff", "Копировать изменения"),
            Self::Open => ("Open file", "Открыть файл"),
            Self::Menu => ("File actions", "Действия с файлом"),
            Self::ZoomIn => ("Zoom in", "Увеличить"),
            Self::ZoomOut => ("Zoom out", "Уменьшить"),
            Self::Numbers => ("Line numbers", "Номера строк"),
            Self::Wrap => ("Wrap long lines", "Переносить длинные строки"),
            _ => ("", ""),
        };
        if russian {
            ru
        } else {
            en
        }
    }

    pub fn draw<B: TextBackend>(self, ui: &mut Ui<'_, B>, r: Rect, c: Color, button: bool) {
        let k = ui.scale;
        let x = (r.x + r.w * 0.5 - 8. * k).round();
        let y = (r.y + r.h * 0.5 - 8. * k).round();
        let rect = |a: f32, b: f32, w: f32, h: f32| Rect::new(x + a * k, y + b * k, w * k, h * k);
        let point = |(a, b): (f32, f32)| (x + a * k, y + b * k);
        let stroke = 1.35 * k;
        let hover = button && ui.hovered(r);
        let p = ui.palette;
        let dl = &mut ui.gfx.dl;
        let color = if hover {
            dl.round_rect(r.inset(k, k), p.selected, 4. * k);
            p.text
        } else {
            c
        };
        match self {
            Self::Numbers => {
                for i in [5., 10.] {
                    dl.rect(rect(2., i, 12., 1.4), color);
                    dl.polyline(&[(i + 1.5, 2.), (i - 0.5, 14.)].map(point), stroke, color);
                }
            }
            Self::Wrap => {
                dl.rect(rect(1., 3., 14., 1.4), color);
                dl.polyline(&[(2., 8.), (13., 8.), (14.5, 9.5), (14.5, 11.), (13., 12.5), (7., 12.5)].map(point), stroke, color);
                dl.chevron(point((7.5, 12.5)), 5. * k, 180., stroke, color);
            }
            Self::SendAgain => {
                let arc: [(f32, f32); 33] = std::array::from_fn(|i| {
                    let angle = (-156. + i as f32 * 300. / 32.).to_radians();
                    point((8. + 5.75 * angle.cos(), 8. + 5.75 * angle.sin()))
                });
                dl.polyline(&arc, stroke, color);
                dl.polyline(&[(2.5, 1.5), (2.5, 6.), (7., 6.)].map(point), stroke, color);
            }
            Self::CopyMessage | Self::Copy | Self::CopyDiff => {
                dl.outline(rect(5., 5., 9., 10.), color, 2. * k, stroke);
                dl.polyline(&[(3., 11.), (2., 11.), (2., 2.), (10., 2.), (10., 3.)].map(point), stroke, color);
                if matches!(self, Self::CopyDiff) {
                    dl.rect(rect(7., 8., 5., 1.2), color);
                    dl.rect(rect(7., 11., 5., 1.2), color);
                }
            }
            Self::CopyPath => {
                dl.polyline(&[(6., 6.), (9.5, 2.5), (12.5, 2.5), (14., 4.), (14., 6.5), (10., 10.5)].map(point), stroke, color);
                dl.polyline(&[(10., 10.), (6.5, 13.5), (3.5, 13.5), (2., 12.), (2., 9.5), (6., 5.5)].map(point), stroke, color);
                dl.polyline(&[(5.5, 10.5), (10.5, 5.5)].map(point), stroke, color);
            }
            Self::Open => {
                dl.polyline(&[(7., 3.), (2., 3.), (2., 14.), (13., 14.), (13., 9.)].map(point), stroke, color);
                dl.polyline(&[(9., 2.), (14., 2.), (14., 7.)].map(point), stroke, color);
                dl.polyline(&[(13.5, 2.5), (7., 9.)].map(point), stroke, color);
            }
            Self::Menu => {
                for i in [2., 7., 12.] {
                    dl.circle(rect(i, 7., 2.2, 2.2), color)
                }
            }
            Self::Document => {
                dl.polyline(&[(3., 1.5), (9., 1.5), (13., 5.5), (13., 14.5), (3., 14.5), (3., 1.5)].map(point), stroke, color);
                dl.polyline(&[(9., 2.), (9., 6.), (13., 6.)].map(point), stroke, color);
            }
            Self::Source => {
                dl.chevron(point((3., 8.)), 7. * k, 180., stroke, color);
                dl.chevron(point((13., 8.)), 7. * k, 0., stroke, color);
                dl.polyline(&[(6.5, 13.5), (9.5, 2.5)].map(point), stroke, color);
            }
            Self::Shield => {
                dl.polyline(&[(8., 1.), (14., 3.5), (14., 8.), (12.5, 11.5), (8., 15.), (3.5, 11.5), (2., 8.), (2., 3.5), (8., 1.)].map(point), stroke, color);
                dl.round_rect(rect(7.2, 4.5, 1.6, 4.), color, k);
                dl.circle(rect(7.1, 10., 1.8, 1.8), color);
            }
            Self::ZoomIn | Self::ZoomOut => {
                dl.round_rect(rect(2., 7.25, 12., 1.5), color, k);
                if matches!(self, Self::ZoomIn) {
                    dl.round_rect(rect(7.25, 2., 1.5, 12.), color, k);
                }
            }
        }
    }
}
