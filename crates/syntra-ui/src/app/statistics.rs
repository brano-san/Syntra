use super::*;
use syntra_core::statistics::{Dataset, Dimension as Dim, Interval, Metric, Query, Range as Period, Report, Task};
use std::collections::BTreeSet;

mod draw;
mod chart;
mod trends;
mod labels;
mod tables;
mod menus;
mod calendar;
mod history;
pub(super) use history::page_numbers;
mod input;
#[cfg(test)]
mod tests;
use labels::*;
pub(super) use labels::menu_title;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Menu {
    Dates,
    Custom,
    Filters,
    Values(Dim),
    Trends,
    Metric,
    Group,
    Interval,
    Chart,
    Export,
    Clear,
    Columns,
    Search,
    Lines,
    Page,
    Size,
}
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Op {
    Toggle,
    Close,
    Reload,
    Menu(Menu),
    Search(String),
    Date(Period),
    Shift(i32),
    Filter(Dim, String),
    Reset,
    TrendList(Menu),
    ResetTrends,
    Coverage,
    TokenInfo(usize),
    CacheRate(bool),
    CacheSeries(usize),
    Group(Dim),
    Metric(Metric),
    Interval(Interval),
    Chart(usize),
    Legend(String),
    Isolate(String),
    Sort(usize),
    Column(usize),
    Variants,
    ProjectSort(usize),
    Page(usize),
    PageButton { target: usize, index: usize, bottom: bool },
    PageSize(usize),
    History(Option<u64>),
    Straight(bool),
    Year(i32),
    Skyline(bool),
    Tracked(bool),
    Day(usize),
    Level(usize),
    Plot(usize),
    Pan(usize, i32),
    Detail(usize),
    Save(Dataset, bool),
    Clear,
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
    scroll: f32,
    max: f32,
    pub(super) area: Rect,
    track: Rect,
    drag: Option<(usize, f32)>,
    tables: [Rect; 3],
    tracks: [Rect; 3],
    pan: [f32; 3],
    pan_max: [f32; 3],
    project_sort: usize,
    project_asc: bool,
    back: (usize, f32),
    history_top: f32,
    reveal_page: bool,
    skyline: bool,
    tracked: bool,
    calendar: calendar::Cache,
    day_tip: Option<(Rect, String)>,
    tilt: Tween,
    level: Option<usize>,
    cursor: [usize; 2],
    key_tip: Option<(f32, f32)>,
    trend_list: Option<Menu>,
    cache_rate: bool,
    muted: [bool; 3],
    metric: Metric,
    chart_type: usize,
    hidden: BTreeSet<String>,
    sort: usize,
    ascending: bool,
    columns: BTreeSet<usize>,
    pending: bool,
    busy: bool,
    tooltip: Option<String>,
    fade: Option<Instant>,
    expanded: [bool; 2],
    export: bool,
    exported: bool,
}
impl Dashboard {
    pub(super) fn received(&mut self, request: u64, report: Option<Arc<Report>>) {
        if request != self.request {
            return;
        }
        self.loading = false;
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
            self.refresh = Some(Instant::now() + if r.indexing { Duration::from_secs(1) } else { Duration::from_millis(r.midnight_ms.max(1000)) });
            self.tracked &= chart::narrower(&r);
            self.calendar = calendar::Cache::default();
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
        if let Some(r) = &d.report {
            let last = r.history_count.saturating_sub(1) / d.query.limit();
            if !d.pending && !d.error && d.query.page > last {
                d.query.page = last;
                self.stats_request(Task::Load);
                return;
            }
        }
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
        self.stats.drag = None;
        self.stats.refresh = None;
        self.refresh_docs = true;
    }
    pub(super) fn stats_action(&mut self, op: Op, anchor: Rect, cx: &mut dyn WindowCx) {
        let d = &mut self.stats;
        if d.busy && matches!(op, Op::Clear | Op::Save(..)) {
            return;
        }
        let setting = matches!(op, Op::TrendList(_) | Op::ResetTrends | Op::Straight(_) | Op::Group(_) | Op::Metric(_) | Op::Interval(_) | Op::Chart(_));
        if setting {
            if !matches!(op, Op::TrendList(_)) {
                d.trend_list = None;
            }
            self.focused = Some(Action::Stats(Op::Menu(Menu::Trends)));
        } else if !matches!(op, Op::Filter(..) | Op::Column(..) | Op::Toggle | Op::Skyline(_)) {
            self.focused = None;
        }
        if matches!(op, Op::Date(_) | Op::Shift(_) | Op::Day(_) | Op::Reset | Op::Clear) {
            d.tracked = false;
            d.cursor = [0; 2];
        }
        let preserve = setting || matches!(op, Op::Reload | Op::Variants | Op::Toggle | Op::Year(..));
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
                d.tracked = false;
                d.metric = self.settings.statistics_metric;
                d.query.group = self.settings.statistics_group;
                d.query.interval = self.settings.statistics_interval;
                d.chart_type = chart::preference(self.settings.statistics_chart, d.metric);
                d.saved = Some((self.focus, self.focused.take()));
                self.focus = Region::Document;
                d.query.range = self.settings.statistics_range.clone();
                self.drawer = false;
            }
            Op::Menu(m) => {
                if m == Menu::Trends {
                    d.trend_list = None;
                    self.focused = Some(Action::Stats(Op::Menu(Menu::Trends)));
                }
                self.show(Panel::Stats(m), anchor);
                return;
            }
            Op::TrendList(m) => {
                d.trend_list = (d.trend_list.as_ref() != Some(&m)).then_some(m);
                return;
            }
            Op::ResetTrends => {
                d.metric = Metric::Tokens;
                d.chart_type = 1;
                d.query.group = Dim::Provider;
                d.query.interval = Interval::Auto;
                d.hidden.clear();
                self.settings.statistics_metric = d.metric;
                self.settings.statistics_chart = None;
                self.settings.statistics_straight = false;
                self.settings.statistics_group = d.query.group;
                self.settings.statistics_interval = d.query.interval;
            }
            Op::TokenInfo(_) | Op::Coverage => {
                self.focused = Some(Action::Stats(op));
                return;
            }
            Op::CacheRate(rate) => {
                d.cache_rate = rate;
                self.focused = Some(Action::Stats(op));
                return;
            }
            Op::CacheSeries(i) => {
                if let Some(hidden) = d.muted.get_mut(i) {
                    *hidden ^= true;
                }
                if d.muted.iter().all(|v| *v) {
                    d.muted = [false; 3];
                }
                self.focused = Some(Action::Stats(op));
                return;
            }
            Op::Search(s) => d.query.search = s,
            Op::Straight(v) => {
                if d.chart_type >= 3 {
                    return;
                }
                self.settings.statistics_straight = v;
                self.save_settings();
                return;
            }
            Op::Year(n) => d.query.calendar_shift = (d.query.calendar_shift + n).clamp(-999, 0),
            Op::Tracked(tracked) => {
                d.tracked = tracked && !d.loading && d.report.as_ref().is_some_and(|r| chart::narrower(r));
                d.cursor[0] = 0;
                return;
            }
            Op::Skyline(skyline) => {
                d.skyline = skyline;
                return;
            }
            Op::Day(i) => {
                let Some(date) = d.report.as_ref().and_then(|r| r.days.keys().nth(i)).cloned() else { return };
                d.query.range = Period::Custom(date.clone(), date);
                d.query.shift = 0;
            }
            Op::Level(i) => {
                d.level = (d.level != Some(i)).then_some(i);
                return;
            }
            Op::Plot(i) => {
                self.focused = Some(Action::Stats(Op::Plot(i)));
                return;
            }
            Op::Pan(i, n) => {
                d.pan[i] = (d.pan[i] + n as f32 * 112. * self.scale).clamp(0., d.pan_max[i]);
                return;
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
            }
            Op::Reset => {
                d.query.filters.clear();
                d.query.search.clear();
                d.hidden.clear();
                d.query.shift = 0;
            }
            Op::Group(dim) => {
                d.query.group = dim;
                self.settings.statistics_group = dim;
                d.hidden.clear();
            }
            Op::Metric(metric) => {
                d.metric = metric;
                self.settings.statistics_metric = metric;
                d.chart_type = chart::preference(self.settings.statistics_chart, d.metric);
                self.save_settings();
                return;
            }
            Op::Interval(i) => {
                d.query.interval = i;
                self.settings.statistics_interval = i;
            }
            Op::Chart(i) => {
                if i >= 5 || !d.metric.additive() && matches!(i, 2 | 4) {
                    return;
                }
                d.chart_type = i;
                self.settings.statistics_chart = Some(i as u8);
                self.save_settings();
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
                self.show(Panel::Stats(Menu::Columns), anchor);
                return;
            }
            Op::More(projects) => {
                d.expanded[usize::from(projects)] ^= true;
                return;
            }
            Op::Variants => {
                d.query.split_models = !d.query.split_models;
            }
            Op::ProjectSort(i) => {
                d.project_asc = d.project_sort == i && !d.project_asc;
                d.project_sort = i;
                return;
            }
            Op::Page(n) | Op::PageButton { target: n, .. } => {
                d.query.page = n;
                d.reveal_page = true;
                self.stats_request(Task::Load);
                return;
            }
            Op::PageSize(n) => {
                d.query.page_size = n;
                d.query.page = 0;
                d.reveal_page = true;
                self.stats_request(Task::Load);
                return;
            }
            Op::History(chat) => {
                if chat.is_some() {
                    d.back = (d.query.page, d.scroll);
                    d.query.page = 0;
                    d.reveal_page = true;
                } else {
                    (d.query.page, d.scroll) = d.back;
                }
                d.query.history_chat = chat;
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
        if !preserve {
            d.query.page = 0;
            d.query.history_chat = None;
            d.reveal_page = false;
            d.scroll = 0.;
        }
        if setting {
            self.save_settings();
        }
        self.stats_request(Task::Load);
    }
}
