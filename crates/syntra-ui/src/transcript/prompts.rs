use super::*;
use cache::Format;

pub(super) const LIMIT: usize = 10;
pub(super) const PREVIEW: usize = 7;

pub(super) struct Motion {
    block: BlockId,
    start: Instant,
    from: f32,
}

impl Motion {
    fn value(&self, now: Instant, open: bool) -> f32 {
        let t = (now.saturating_duration_since(self.start).as_secs_f32() / 0.19).min(1.);
        self.from + (f32::from(open) - self.from) * (1. - (1. - t).powi(3))
    }
}

pub(super) struct Search {
    block: BlockId,
    query: String,
    next: usize,
    backwards: bool,
    wrap: bool,
    prefixes: Vec<String>,
    mark: Option<(Range<usize>, Option<Instant>)>,
}

impl Search {
    pub fn highlight(&self, id: BlockId) -> Option<Range<usize>> {
        self.mark.as_ref().filter(|(_, deadline)| id == self.block && deadline.is_some()).map(|(range, _)| range.clone())
    }
}

impl TranscriptView {
    pub(super) fn prompt_toggle(&mut self, e: Expanded) {
        let now = Instant::now();
        let open = self.state.expanded.contains(&e);
        let from = self.interact.prompt_motion.as_ref().filter(|m| m.block == e.block).map_or(f32::from(open), |m| m.value(now, open));
        self.interact.prompt_motion = Some(Motion { block: e.block, start: now, from });
        self.interact.prompt_search = None;
        if open && self.scroll.top > self.heights.top(e.block.0 as usize) {
            self.reveal(e.block);
        } else {
            self.pin_header(e.block);
        }
    }

    pub(crate) fn find_prompt(&mut self, block: BlockId, query: String) {
        let next = self.interact.prompt_search.as_ref().filter(|s| s.block == block && s.query == query).and_then(|s| s.mark.as_ref()).map_or(0, |(range, _)| range.end);
        self.interact.prompt_search = (!query.is_empty() && query.len() <= 4096).then_some(Search { block, query, next, backwards: false, wrap: next != 0, prefixes: Vec::new(), mark: None });
        self.idle = None;
    }

    pub(crate) fn next_prompt_match(&mut self, backwards: bool) -> bool {
        let Some(search) = &mut self.interact.prompt_search else { return false };
        let Some((range, _)) = search.mark.take() else { return false };
        search.next = if backwards { range.start } else { range.end };
        search.backwards = backwards;
        search.wrap = true;
        let block = search.block;
        self.reveal(block);
        true
    }

    pub(super) fn update_prompt_search<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, doc: &Document) {
        let Some(mut search) = self.interact.prompt_search.take() else { return };
        let block = search.block;
        if let Some((_, deadline)) = search.mark.as_mut() {
            if let Some(until) = *deadline {
                if ui.now < until {
                    ui.wake_in(until - ui.now);
                } else {
                    *deadline = None;
                }
            }
            self.interact.prompt_search = Some(search);
            return;
        }
        if !matches!(self.state.scroll, Scroll::Reading { at, .. } if at.block == block && at.byte == 0) || self.scroll.motion != 0. {
            return;
        }
        let Some(record) = doc.block(block) else {
            self.interact.prompt_search = Some(search);
            return;
        };
        let Body::User { text, .. } = &record.body else { return };
        let cursor = text.floor_char_boundary(search.next.min(text.len()));
        let (start, end) = if search.backwards { (text.ceil_char_boundary(cursor.saturating_sub(64 * 1024)), cursor) } else { (cursor, text.floor_char_boundary((cursor + 64 * 1024).min(text.len()))) };
        let found = if search.prefixes.is_empty() {
            let mut matcher = frame::Search::new(&search.query);
            let mut ranges = matcher.ranges(&text[start..end]);
            if search.backwards {
                ranges.last()
            } else {
                ranges.next()
            }
        } else {
            let mut word = String::new();
            let mut result = None;
            let mut previous = text[..start].ends_with(char::is_alphanumeric);
            for (relative, c) in text[start..end].char_indices() {
                let boundary = !previous && c.is_alphanumeric();
                previous = c.is_alphanumeric();
                if !boundary {
                    continue;
                }
                word.clear();
                let suffix = &text[start + relative..end];
                for c in suffix.chars().take_while(|c| c.is_alphanumeric()) {
                    word.extend(c.to_lowercase());
                    if word.len() >= search.query.len() * 3 {
                        break;
                    }
                }
                if let Some(prefix) = search.prefixes.iter().find(|p| word.starts_with(p.as_str())) {
                    let mut len = 0;
                    let bytes = suffix
                        .chars()
                        .take_while(|c| {
                            if len >= prefix.len() {
                                return false;
                            }
                            len += c.to_lowercase().map(char::len_utf8).sum::<usize>();
                            true
                        })
                        .map(char::len_utf8)
                        .sum::<usize>();
                    result = Some(relative..relative + bytes);
                    if !search.backwards {
                        break;
                    }
                }
            }
            result
        };
        if let Some(range) = found {
            let at = pos(block, Leaf::Text, (start + range.start) as u64);
            self.commit(Scroll::Reading { at, offset: -36. }, self.scroll.top, scroll::Input::new("action", "prompt.search", 0.));
            self.scroll.local = None;
            let duration = Duration::from_secs(4);
            search.mark = Some((start + range.start..start + range.end, Some(ui.now + duration)));
            ui.wake_in(duration);
        } else {
            let overlap = 4 * search.query.len();
            if search.backwards && start > 0 {
                search.next = start + overlap;
            } else if !search.backwards && end < text.len() {
                search.next = end - overlap;
            } else if search.wrap {
                search.next = if search.backwards { text.len() } else { 0 };
                search.wrap = false;
            } else if search.prefixes.is_empty() {
                search.prefixes = search.query.split(|c: char| !c.is_alphanumeric()).filter(|s| !s.is_empty()).take(32).map(str::to_lowercase).collect();
                if search.prefixes.is_empty() || search.prefixes.as_slice() == [search.query.as_str()] {
                    return;
                }
                search.next = if search.backwards { text.len() } else { 0 };
            } else {
                return;
            }
            ui.wake_in(Duration::ZERO);
        }
        self.interact.prompt_search = Some(search);
    }
}

pub(super) fn label<B: TextBackend>(ui: &Ui<'_, B>, open: bool) -> &'static str {
    if open {
        ui.say("Show less", "Свернуть")
    } else {
        ui.say("Show more", "Показать полностью")
    }
}

pub(super) fn draw_control<B: TextBackend>(ui: &mut Ui<'_, B>, rect: Rect, name: &str, fraction: f32) {
    let c = if ui.hovered(rect) { ui.palette.text } else { ui.palette.secondary };
    let arrow = ui.px(18.).min(rect.w);
    ui.label(Rect { w: rect.w - arrow, ..rect }, name, TextRole::Caption, c);
    ui.gfx.dl.chevron((rect.right() - arrow / 2., rect.y + rect.h / 2.), ui.px(8.), 90. + 180. * fraction, ui.px(1.), c);
}

pub(super) fn fade<B: TextBackend>(ui: &mut Ui<'_, B>, rect: Rect, amount: f32) {
    for step in 0..16 {
        let y = (rect.y + rect.h * step as f32 / 16.).round();
        let bottom = (rect.y + rect.h * (step + 1) as f32 / 16.).round();
        ui.gfx.dl.rect(Rect::new(rect.x, y, rect.w, bottom - y), ui.palette.input.alpha((step as f32 * 12. * amount) as u8));
    }
}

impl<B: TextBackend> Builder<'_, '_, '_, B> {
    fn prompt_button(&mut self, x: f32, w: f32, open: bool, fraction: f32) {
        let width = (self.ui.measure(label(self.ui, open), TextRole::Caption).ceil() + self.px(20.)).min(w);
        let h = self.px(24.).max(self.ui.line_height(TextRole::Caption));
        self.item(Rect::new(x, self.y, width, h), Draw::Prompt(open, fraction), Some(Action::Expand(Expanded::new(self.block.id, None))));
        self.y += h;
    }

    pub(super) fn prompt(&mut self, text: &str, x: f32, w: f32) {
        let role = TextRole::Prose;
        let color = self.ui.palette.text;
        if !self.ui.palette.collapse_prompts {
            self.plain(text, role, color, x, w, 0);
            return;
        }
        let mut size = text.floor_char_boundary(text.len().min(2048));
        let sample = loop {
            let end = if size == text.len() { size } else { text[..size].match_indices('\n').nth(LIMIT + 1).map_or(size, |(i, _)| i) };
            let laid = self.cache.layout(self.ui, LayoutText::Plain(&text[..end], 0), Format { role, width: w, color, wrap: true }, None, self.stats);
            if laid.layout.lines().len() > LIMIT || end == text.len() || size >= 16384 {
                break laid;
            }
            size = text.floor_char_boundary((size * 2).min(text.len()));
        };
        let lines = sample.layout.lines();
        if lines.len() <= LIMIT {
            if sample.rich.text.len() == text.len() {
                let h = sample.layout.height();
                self.item(Rect::new(x, self.y, w, h), Draw::Text(Leaf::Text, sample), None);
                self.y += h;
            } else {
                self.plain(text, role, color, x, w, 0);
            }
            return;
        }
        let line = sample.layout.height() / lines.len() as f32;
        let viewport = (self.window.end - self.window.start) / 3.;
        let preview = ((viewport / line * 0.52) as usize).clamp(3, PREVIEW);
        let id = self.block.id;
        let expanded = self.state.expanded.contains(&Expanded::new(id, None));
        let end = lines[preview - 1].range.end;
        self.scene.expand_prompt = !expanded && self.interact.prompt_search.as_ref().and_then(|s| s.highlight(id)).is_some_and(|r| r.end > end);
        let open = expanded || self.scene.expand_prompt;
        let mut fraction = f32::from(open);
        if let Some(motion) = self.interact.prompt_motion.as_ref().filter(|m| m.block == id && self.ui.animate && !self.scene.expand_prompt) {
            let value = motion.value(self.ui.now, open);
            if (value - fraction).abs() > 0.001 {
                fraction = value;
                self.ui.animate();
            }
        }
        let huge = sample.rich.text.len() < text.len() || sample.layout.height() > viewport * 1.5;
        if open && (text.len() > 16384 || sample.layout.height().max(self.meta.lines as f32 * line) > viewport * 1.5) {
            self.prompt_button(x, w, true, fraction);
            self.y += self.px(3.);
        }
        let short = line * preview as f32;
        if huge && open {
            self.plain(text, role, color, x, w, 0);
        } else if huge || fraction == 0. {
            self.text(LayoutText::Plain(&text[..end], 0), role, color, x, w, Leaf::Text);
        } else {
            let h = short + (sample.layout.height() - short) * fraction;
            self.item(Rect::new(x, self.y, w, h), Draw::Text(Leaf::Text, sample), None);
            self.y += h;
        }
        if !open || !huge && fraction < 1. {
            self.item(Rect::new(x, self.y - line * 1.5, w, line * 1.5), Draw::Fade(1. - fraction), None);
        }
        self.y += self.px(3.);
        self.prompt_button(x, w, open, fraction);
    }
}
