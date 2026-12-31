use super::*;
use icons::Glyph;
use syntra_core::transcript::{AgentActivity, ViewedImage};

fn wording(status: WorkerStatus, many: bool, ru: bool) -> &'static str {
    let (en, one, several) = match status {
        WorkerStatus::Running => ("started work", "начал работу", "начали работу"),
        WorkerStatus::Paused => ("reached a limit", "достиг лимита", "достигли лимита"),
        WorkerStatus::Idle => ("paused", "приостановил работу", "приостановили работу"),
        WorkerStatus::Completed => ("finished work", "завершил работу", "завершили работу"),
        WorkerStatus::Failed => ("failed", "завершил работу с ошибкой", "завершили работу с ошибкой"),
        WorkerStatus::Stopped => ("stopped", "остановлен", "остановлены"),
        WorkerStatus::Lost => ("lost connection", "потерял связь", "потеряли связь"),
    };
    if !ru {
        en
    } else if many {
        several
    } else {
        one
    }
}

#[derive(Default)]
pub(super) struct AgentLine {
    pub text: String,
    names: Vec<(usize, Range<usize>)>,
}

impl AgentLine {
    fn summary(agents: &[AgentActivity], ru: bool) -> Option<Self> {
        let mut seen = HashSet::new();
        let mut completed = 0;
        let mut failed = 0;
        for event in agents.iter().rev() {
            if seen.insert((&event.id, event.run)) {
                completed += usize::from(event.status == WorkerStatus::Completed);
                failed += usize::from(matches!(event.status, WorkerStatus::Failed | WorkerStatus::Lost));
            }
        }
        let count = seen.len();
        if count < 2 || count == agents.len() && count <= 4 {
            return None;
        }
        let mut text = if ru { format!("Агенты · завершено {completed}/{count}") } else { format!("Agents · {completed}/{count} done") };
        if failed > 0 {
            text.push_str(&if ru { format!(" · ошибок {failed}") } else { format!(" · {failed} failed") });
        }
        Some(Self { text, names: Vec::new() })
    }

    pub fn new<B: TextBackend>(ui: &mut Ui<'_, B>, agents: &[AgentActivity], width: f32) -> Self {
        if agents.is_empty() {
            return Self::default();
        }
        if let Some(summary) = Self::summary(agents, ui.russian) {
            return summary;
        }
        let line = Self::compose(agents, ui.russian);
        if ui.measure(&line.text, TextRole::Control) <= width {
            return line;
        }
        let first = &agents[0];
        let count = agents.len();
        let same = count > 1 && agents.iter().all(|a| a.status == first.status);
        let suffix = if same {
            format!(" +{} {}", count - 1, wording(first.status, true, ui.russian))
        } else if count > 1 {
            format!(" {} · +{}", wording(first.status, false, ui.russian), count - 1)
        } else {
            format!(" {}", wording(first.status, false, ui.russian))
        };
        let available = (width - ui.measure(&suffix, TextRole::Control)).max(ui.px(32.));
        let name = work::truncate(ui, line.text[line.names[0].1.clone()].into(), available);
        Self { text: format!("{name}{suffix}"), names: vec![(0, 0..name.len())] }
    }

    fn compose(agents: &[AgentActivity], ru: bool) -> Self {
        let mut line = Self::default();
        for (index, event) in agents.iter().take(4).enumerate() {
            let previous = index > 0 && agents[index - 1].status == event.status;
            let next = index < 3 && agents.get(index + 1).is_some_and(|a| a.status == event.status);
            if previous {
                line.text.push_str(if next {
                    ", "
                } else if ru {
                    " и "
                } else {
                    " and "
                });
            } else if index > 0 {
                line.text.push_str(" · ");
            }
            let start = line.text.len();
            let name = pick(&event.name, ru);
            line.text.extend(name.split_whitespace().take(12).collect::<Vec<_>>().join(" ").chars().take(72));
            line.names.push((index, start..line.text.len()));
            if !next {
                line.text.push(' ');
                line.text.push_str(wording(event.status, previous, ru));
            }
        }
        if agents.len() > 4 {
            line.text.push_str(&format!(" · +{}", agents.len() - 4));
        }
        line
    }
}

impl<B: TextBackend> Builder<'_, '_, '_, B> {
    fn agent_icon(&mut self, agent: &AgentActivity, x: f32, row: Rect) {
        let hash = cache::hash(&agent.id);
        let p = self.ui.palette;
        let color = [p.blue, p.green, p.amber, p.accent][hash as usize % 4];
        self.item(Rect::new(x, row.y, self.px(16.), row.h), Draw::Glyph(Glyph::Agent((hash >> 3) as u8), color), None);
    }

    pub fn agent_icons(&mut self, agents: &[AgentActivity], row: Rect) -> f32 {
        let mut seen = HashSet::new();
        let limit = if self.w < self.px(260.) { 1 } else { 3 };
        for agent in agents {
            if seen.insert(&agent.id) {
                self.agent_icon(agent, self.px(18. * (seen.len() - 1) as f32), row);
                if seen.len() == limit {
                    break;
                }
            }
        }
        self.px(18. * seen.len() as f32 + 4.)
    }

    pub fn agent_links(&mut self, agents: &[AgentActivity], line: AgentLine, bounds: Rect) {
        for (i, range) in line.names {
            let x = bounds.x + self.ui.measure(&line.text[..range.start], TextRole::Control);
            let right = bounds.right().min(bounds.x + self.ui.measure(&line.text[..range.end], TextRole::Control));
            if right > x {
                let agent = &agents[i];
                let name = pick(&agent.name, self.ui.russian).into_owned();
                self.item(Rect::new(x, bounds.y, right - x, bounds.h), Draw::Target(name.clone(), Some(name), None), Some(Action::Agent(agent.id.clone())));
            }
        }
    }

    pub fn agent_details(&mut self, agents: &[AgentActivity]) {
        let p = self.ui.palette;
        for event in agents {
            let row = self.rect(26.);
            if row.bottom() > self.window.start && row.y < self.window.end {
                self.agent_icon(event, self.px(12.), row);
                let x = self.px(34.);
                let status = wording(event.status, false, self.ui.russian);
                let color = match event.status {
                    WorkerStatus::Failed | WorkerStatus::Lost => p.red,
                    WorkerStatus::Stopped | WorkerStatus::Paused => p.amber,
                    _ => p.secondary,
                };
                let time = if self.w > self.px(320.) { self.px(50.) } else { 0. };
                let suffix = (self.ui.measure(status, TextRole::Caption) + self.px(8.)).min(self.w * 0.5);
                let width = (self.w - x - suffix - time).max(1.);
                let name = Rect::new(x, row.y, width, row.h);
                let title = pick(&event.name, self.ui.russian).into_owned();
                self.label(name, &title, TextRole::Control, p.blue);
                self.item(name, Draw::Target(title.clone(), Some(title), None), Some(Action::Agent(event.id.clone())));
                self.label(Rect::new(name.right() + self.px(4.), row.y, suffix, row.h), status, TextRole::Caption, color);
                if time > 0. {
                    self.item(Rect::new(self.w - time, row.y, time, row.h), Draw::Time(event.at_ms), None);
                }
            }
            self.y += row.h;
        }
    }

    pub fn thumbnails(&mut self, images: &[ViewedImage], first: usize) {
        if images.is_empty() {
            return;
        }
        let p = self.ui.palette;
        let gap = self.px(8.);
        let left = self.px(22.);
        let width = self.px(140.).min((self.w - left).max(1.));
        let height = self.px(80.);
        let start = self.y + self.px(4.);
        let columns = ((self.w - left + gap) / (width + gap)).floor().max(1.) as usize;
        let rows = images.len().div_ceil(columns);
        self.y = start + rows as f32 * (height + gap);
        self.item(Rect::new(self.px(8.), start, self.px(1.).max(1.), self.y - start - gap), Draw::Fill(p.border, 0.), None);
        let mut errors = Vec::new();
        for (local, view) in images.iter().enumerate() {
            let index = first + local;
            let y = start + (local / columns) as f32 * (height + gap);
            let key = self.texture_key(&view.image, index);
            let info = self.context.images.iter().rev().find(|j| j.key == key);
            let error = info.and_then(|j| j.error.as_deref());
            if let Some(error) = error {
                errors.push((index, error));
            }
            if y + height < self.window.start || y > self.window.end {
                continue;
            }
            let x = left + (local % columns) as f32 * (width + gap);
            let area = Rect::new(x, y, width, height);
            self.item(area, Draw::Fill(p.code, self.px(6.)), None);
            if error.is_some() {
                let image = pictures::image(self.block, self.context.root, index, view.image.clone());
                let pic = Rc::new(scene::Picture { key, image, alt: view.alt.clone() });
                let icon = Rect::new(x + (width - self.px(18.)) * 0.5, y + self.px(9.), self.px(18.), self.px(18.));
                self.item(icon, Draw::Glyph(Glyph::Photograph, p.decoration), None);
                let label = format!("{} {}", self.say("Image", "Изображение"), index + 1);
                let cx = |s: &str, ui: &mut Ui<'_, B>| {
                    let w = ui.measure(s, TextRole::Caption).min(width);
                    Rect::new(x + (width - w) * 0.5, y + height * 0.36, w + 1., height * 0.26)
                };
                let caption = cx(&label, self.ui);
                self.label(caption, label, TextRole::Caption, p.secondary);
                let retry = self.say("Retry", "Повторить");
                let rect = cx(retry, self.ui);
                self.item(Rect { y: rect.bottom(), h: height * 0.33, ..rect }, Draw::Label(retry.into(), TextRole::Caption, p.blue), Some(Action::RetryImage(pic)));
                continue;
            }
            let ratio = info.map_or_else(|| cards::encoded_ratio(&view.image).unwrap_or(width / height), |j| j.width.max(1) as f32 / j.height.max(1) as f32);
            let w = width.min(height * ratio);
            let h = w / ratio;
            let image = pictures::image(self.block, self.context.root, index, view.image.clone());
            let alt = if view.alt.is_empty() { format!("{} {}", self.say("Image", "Изображение"), index + 1) } else { view.alt.clone() };
            let pic = Rc::new(scene::Picture { key, image, alt });
            let picture = Rect::new(x + (width - w) * 0.5, y + (height - h) * 0.5, w, h);
            self.item(picture, Draw::Picture(pic.clone(), w, h), Some(Action::Picture(pic)));
        }
        if !errors.is_empty() {
            let count = errors.len();
            let summary = if self.ui.russian {
                format!("Не удалось загрузить {count} {}", ["изображение", "изображения", "изображений"][work::plural(count as u32)])
            } else {
                format!("Could not load {count} image{}", if count == 1 { "" } else { "s" })
            };
            let expanded = self.interact.image_details == Some((self.block.id, first));
            let row = Rect::new(left, self.y, (self.w - left).max(1.), self.px(26.));
            let disclosure = Rect::new(left, row.y, self.px(14.), row.h);
            self.item(disclosure, Draw::Toggle(expanded, p.secondary), None);
            self.label(Rect::new(disclosure.right() + gap, row.y, (row.w - gap - disclosure.w).max(1.), row.h), &summary, TextRole::Caption, p.secondary);
            self.item(row, Draw::Target(summary, Some(self.say("Show details", "Показать подробности").into()), None), Some(Action::ImageDetails((self.block.id, first))));
            self.y += row.h;
            if expanded {
                for (index, error) in errors {
                    let reason = crate::strings::Lang(self.ui.russian).image_reason(error);
                    let label = format!("{} {} · {reason}", self.say("Image", "Изображение"), index + 1);
                    self.descriptive_text(&label, TextRole::Caption, p.secondary, left, row.w);
                    if let ImageSource::Stored { key, path, .. } = &images[index - first].image {
                        let locate = self.say("Locate original", "Указать исходный файл");
                        let name = path.as_deref().and_then(|p| p.rsplit(['/', '\\']).next()).filter(|s| !s.is_empty());
                        let text = name.map_or_else(|| locate.to_owned(), |file| format!("{locate} · {file}"));
                        let link = Rect::new(left, self.y, row.w, self.px(26.));
                        self.item(link, Draw::Label(text, TextRole::Caption, p.blue), Some(Action::LocateImage(key.clone())));
                        self.y += link.h;
                    }
                }
            }
        }
    }
}
