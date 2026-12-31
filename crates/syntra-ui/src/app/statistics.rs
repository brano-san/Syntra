use super::*;
use syntra_core::statistics::{Dataset, Dimension as Dim, Interval, Metric, Query, Range as Period, Report, Task, PAGE};
use std::collections::BTreeSet;

mod draw;
mod chart;
mod labels;
mod tables;
use labels::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Menu {
    Dates,
    Custom,
    Filters,
    Values(Dim),
    Metric,
    Group,
    Interval,
    Chart,
    Export,
    Clear,
    Columns,
    Search,
}
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Op {
    Toggle,
    Close,
    Reload,
    Menu(Menu),
    Dismiss,
    Date(Period),
    Shift(i32),
    Filter(Dim, String),
    Reset,
    Group(Dim),
    Metric(Metric),
    Interval(Interval),
    Chart(usize),
    Legend(String),
    Isolate(String),
    Sort(usize),
    Column(usize),
    Variants,
    Page(i32),
    Detail(usize),
    Save(Dataset, bool),
    Clear,
    Apply,
    Field,
    More(bool),
}
#[derive(Default)]
pub(super) struct Dashboard {
    pub open: bool,
    query: Query,
    report: Option<Arc<Report>>,
    request: u64,
    loading: bool,
    error: bool,
    pub refresh: Option<Instant>,
    saved: Option<(Region, Option<Action>)>,
    menu: Option<(Menu, Rect)>,
    input: String,
    offset: usize,
    wheel: f32,
    scroll: f32,
    max: f32,
    pub(super) area: Rect,
    table: Rect,

    pan: f32,
    pan_max: f32,
    metric: Metric,
    chart_type: usize,
    hidden: BTreeSet<String>,
    sort: usize,
    ascending: bool,
    columns: BTreeSet<usize>,
    menu_ops: Vec<(String, Op)>,
    cap: usize,
    selected: bool,
    space_used: bool,
    pending: bool,
    busy: bool,
    tooltip: Option<String>,
    fade: Option<Instant>,
    expanded: [bool; 2],
    export: bool,
    exported: bool,
}
impl Dashboard {
    fn type_text(&mut self, text: &str) -> bool {
        let kept = if self.selected { 0 } else { self.input.len() };
        if kept + text.len() >= 256 || text.contains(char::is_control) {
            return false;
        }
        self.input.truncate(kept);
        self.selected = false;
        self.menu_ops.clear();
        self.input.push_str(text);
        self.offset = 0;
        true
    }

    pub(super) fn replace_input(&mut self, text: &str) {
        let selected = std::mem::replace(&mut self.selected, true);
        if !self.type_text(text) {
            self.selected = selected;
        }
    }

    pub(super) fn received(&mut self, request: u64, report: Option<Arc<Report>>) {
        if request != self.request {
            return;
        }
        self.loading = false;
        self.menu_ops.clear();
        self.busy = false;
        if std::mem::take(&mut self.pending) {
            self.refresh = Some(Instant::now());
            self.export = false;
            self.report = None;
            return;
        }
        if report.is_none() && !self.export {
            self.report = None;
        }
        self.error = report.is_none();
        self.exported = self.export && !self.error;
        self.export = false;
        if let Some(r) = report {
            if r.indexing {
                self.refresh = Some(Instant::now() + Duration::from_secs(1));
            }
            self.report = Some(r);
            self.fade = Some(Instant::now());
        }
    }
}
impl App {
    pub(super) fn receive_stats(&mut self, request: u64, report: Option<Arc<Report>>) {
        let d = &mut self.stats;
        if request != d.request {
            return;
        }
        d.received(request, report);
        if d.report.is_some() && !d.error && d.query.range != self.settings.statistics_range {
            self.settings.statistics_range = d.query.range.clone();
            self.save_settings();
        }
    }
    pub(super) fn stats_request(&mut self, task: Task) {
        let d = &mut self.stats;
        if d.busy {
            d.pending |= matches!(task, Task::Load);
            return;
        }
        d.request = d.request.wrapping_add(1);
        d.loading = true;
        d.error = false;
        d.busy = !matches!(task, Task::Load);
        d.export = matches!(task, Task::Export(..));
        d.exported = false;
        d.refresh = None;
        self.effects.push(Effect::Statistics { query: Box::new(d.query.clone()), request: d.request, task });
    }
    pub(super) fn close_stats(&mut self) {
        if !self.stats.open {
            return;
        }
        if let Some((focus, selected)) = self.stats.saved.take() {
            self.focus = focus;
            self.focused = selected;
        }
        self.stats.open = false;
        self.stats.menu = None;
        self.stats.refresh = None;
        self.refresh_docs = true;
    }
    pub(super) fn stats_action(&mut self, op: Op, anchor: Rect, cx: &mut dyn WindowCx) {
        let d = &mut self.stats;
        if d.busy && matches!(op, Op::Clear | Op::Save(..)) {
            return;
        }
        if !matches!(op, Op::Filter(..) | Op::Column(..) | Op::Toggle) {
            self.focused = None;
        }
        d.menu_ops.clear();
        let preserve = matches!(op, Op::Reload | Op::Variants);
        let menu = d.menu.take();
        d.tooltip = None;
        match op {
            Op::Close => {
                self.close_stats();
                return;
            }
            Op::Toggle if d.open => {
                self.close_stats();
                return;
            }
            Op::Toggle => {
                d.open = true;
                d.saved = Some((self.focus, self.focused.take()));
                self.focus = Region::Document;
                d.query.range = self.settings.statistics_range.clone();
                self.drawer = false;
            }
            Op::Dismiss => return,
            Op::Field => {
                d.menu = menu;
                return;
            }
            Op::Menu(m) => {
                d.offset = 0;
                d.input = match m {
                    Menu::Custom => d.report.as_ref().map(|r| format!("{} {}", r.from, r.to)).unwrap_or_default(),
                    Menu::Search => d.query.search.clone(),
                    _ => String::new(),
                };
                d.selected = !d.input.is_empty();
                d.menu_ops.clear();
                d.menu = Some((m, anchor));
                return;
            }
            Op::Apply => {
                if matches!(menu, Some((Menu::Custom, _))) {
                    let mut words = d.input.split_whitespace();
                    if let (Some(a), Some(b), None) = (words.next(), words.next(), words.next()) {
                        d.query.range = Period::Custom(a.into(), b.into());
                        d.query.shift = 0;
                    } else {
                        d.menu = menu;
                        return;
                    }
                } else {
                    d.query.search = d.input.trim().into();
                }
            }
            Op::Clear => {
                if d.error {
                    d.query.range = Period::Thirty;
                    d.query.shift = 0;
                }
                self.stats_request(Task::Clear);
                return;
            }
            Op::Save(data, csv) => {
                if let Some(key) = self.request(Request::Stats(data)) {
                    cx.pick_save(key, self.lang().t(L::Statistics), if csv { "Syntra.csv" } else { "Syntra.json" });
                }
                return;
            }
            Op::Reload => {}
            Op::Date(period) => {
                d.query.range = period;
                d.query.shift = 0;
            }
            Op::Shift(n) => {
                d.query.shift = d.query.shift.saturating_add(n).clamp(-999, 999);
            }
            Op::Filter(dim, value) => {
                let set = d.query.filters.entry(dim).or_default();
                if !set.remove(&value) {
                    set.insert(value);
                }
                if set.is_empty() {
                    d.query.filters.remove(&dim);
                }
                if matches!(menu, Some((Menu::Values(_), _))) {
                    d.menu = menu;
                }
            }
            Op::Reset => {
                d.query.filters.clear();
                d.query.search.clear();
                d.hidden.clear();
                d.query.shift = 0;
            }
            Op::Group(dim) => {
                d.query.group = dim;
                d.hidden.clear();
            }
            Op::Metric(metric) => {
                d.metric = metric;
                if !metric.additive() && matches!(d.chart_type, 2 | 4) {
                    d.chart_type = 0
                }
                return;
            }
            Op::Interval(i) => d.query.interval = i,
            Op::Chart(i) => {
                d.chart_type = i;
                return;
            }
            Op::Legend(name) => {
                if !d.hidden.remove(&name) {
                    d.hidden.insert(name);
                }
                return;
            }
            Op::Isolate(name) => {
                d.hidden = d.report.iter().flat_map(|r| r.chart.iter()).flat_map(|b| b.series.keys()).filter(|k| **k != name).cloned().collect();
                return;
            }
            Op::Sort(i) => {
                d.ascending = d.sort == i && !d.ascending;
                d.sort = i;
                return;
            }
            Op::Column(i) => {
                if !d.columns.remove(&i) {
                    d.columns.insert(i);
                }
                d.menu = menu;
                return;
            }
            Op::More(projects) => {
                d.expanded[usize::from(projects)] ^= true;
                return;
            }
            Op::Variants => {
                d.query.split_models = !d.query.split_models;
            }
            Op::Page(n) => {
                d.query.page = d.query.page.saturating_add_signed(n as isize);
                self.stats_request(Task::Load);
                return;
            }
            Op::Detail(i) => {
                if let Some(e) = d.report.as_ref().and_then(|r| r.history.get(i)).cloned() {
                    if let Some(c) = self.chats.get(&SessionId(e.session)) {
                        let target = c.meta.root.target.clone();
                        self.show_turn_metrics(SessionId(e.session), BlockId(e.block), e.provider, &target, Arc::new(e.summary.clone()), anchor);
                    } else {
                        self.error(if self.lang().0 { "Чат недоступен" } else { "Conversation unavailable" });
                    }
                }
                return;
            }
        }
        d.query.page = 0;
        if d.menu.is_none() && !preserve {
            d.scroll = 0.;
        }
        self.stats_request(Task::Load);
    }
    pub(super) fn stats_event(&mut self, event: &Event, cx: &mut dyn WindowCx) -> bool {
        let d = &mut self.stats;
        let editing = matches!(d.menu, Some((Menu::Search | Menu::Custom | Menu::Values(_), _)));
        let typing = editing && matches!(self.focused, None | Some(Action::Stats(Op::Field)));
        match *event {
            Event::Wheel { x, y, dx, dy, mods, .. } if d.area.contains(x, y) => {
                if d.menu.is_some() {
                    d.wheel -= dy * 3.;
                    d.offset = d.offset.saturating_add_signed(d.wheel as isize);
                    d.wheel = d.wheel.fract();
                } else if d.table.contains(x, y) && (mods.shift || dx != 0.) {
                    d.pan = (d.pan + if dx != 0. { dx } else { -dy } * 57. * self.scale).clamp(0., d.pan_max);
                } else {
                    d.scroll = (d.scroll - dy * 62. * self.scale).clamp(0., d.max);
                }
                true
            }
            Event::Text(ref s) => {
                let command = s == " " && d.space_used;
                if editing && !command && d.type_text(s) {
                    self.focused = None;
                }
                true
            }
            Event::Preedit(_) | Event::Files { .. } => true,
            Event::Key { key, mods, pressed: true, repeat } => {
                if repeat && matches!(key, Key::Escape | Key::Enter | Key::Space) {
                    return true;
                }
                d.space_used = false;
                let op = match key {
                    Key::Escape => {
                        if d.menu.is_some() {
                            Op::Dismiss
                        } else {
                            Op::Close
                        }
                    }
                    Key::Char('f' | 'F') if mods.ctrl => Op::Menu(Menu::Search),
                    Key::Char('a' | 'A') if mods.ctrl && editing => {
                        d.selected = true;
                        return true;
                    }
                    Key::Backspace if editing => {
                        d.menu_ops.clear();
                        if std::mem::take(&mut d.selected) {
                            d.input.clear();
                        } else {
                            d.input.pop();
                        }
                        d.offset = 0;
                        return true;
                    }
                    Key::Enter | Key::Space if self.focused.as_ref().is_some_and(|a| !matches!(a, Action::Stats(_))) => return false,
                    Key::Enter if typing && !matches!(d.menu, Some((Menu::Values(_), _))) => Op::Apply,
                    Key::Tab | Key::Enter | Key::Up | Key::Down | Key::Space if !typing || matches!(d.menu, Some((Menu::Values(_), _))) => {
                        let is_menu = d.menu.is_some();
                        let region = if is_menu { Region::Menu } else { Region::Document };
                        let ops = self.surface.actions.iter().filter(|(_, a, r)| matches!(a, Action::Stats(op) if *op != Op::Field) && *r == region).collect::<Vec<_>>();
                        if key != Key::Enter && key != Key::Space {
                            let back = mods.shift || key == Key::Up;
                            let (pos, len) =
                                if is_menu { (d.menu_ops.iter().position(|(_, op)| matches!(&self.focused,Some(Action::Stats(active)) if active==op)), d.menu_ops.len()) } else { (ops.iter().position(|(_, a, _)| Some(a) == self.focused.as_ref()), ops.len()) };
                            if len == 0 {
                                return true;
                            }
                            let i = if back { (pos.unwrap_or(0) + len - 1) % len } else { pos.map_or(0, |p| (p + 1) % len) };
                            self.focused = Some(if is_menu {
                                d.offset = d.offset.min(i).max((i + 1).saturating_sub(d.cap));
                                Action::Stats(d.menu_ops[i].1.clone())
                            } else {
                                ops[i].1.clone()
                            });
                            return true;
                        }
                        let Some((id, Action::Stats(op), _)) = ops.into_iter().find(|(_, a, _)| self.focused.as_ref() == Some(a)) else { return true };
                        let anchor = self.surface.tree.nodes.iter().find(|n| n.id == *id).map(|n| n.bounds).unwrap_or_default();
                        d.space_used = key == Key::Space;
                        self.stats_action(op.clone(), anchor, cx);
                        return true;
                    }
                    Key::Home => {
                        d.scroll = 0.;
                        return true;
                    }
                    Key::End => {
                        d.scroll = d.max;
                        return true;
                    }
                    Key::PageDown | Key::PageUp => {
                        d.scroll = (d.scroll + d.area.h * if key == Key::PageDown { 0.8 } else { -0.8 }).clamp(0., d.max);
                        return true;
                    }
                    Key::Char('k' | 'K') if mods.ctrl && !editing => return false,
                    _ => return true,
                };
                let anchor = Rect::new(d.area.x + 20., d.area.y + 44., 100., 1.);
                self.stats_action(op, anchor, cx);
                true
            }
            _ => false,
        }
    }
}
