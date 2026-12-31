use super::*;

impl Menu {
    pub(in crate::app) fn editable(&self) -> bool {
        matches!(self, Self::Search | Self::Custom | Self::Page | Self::Values(_))
    }
    pub(in crate::app) fn hint(&self, ru: bool) -> &'static str {
        match self {
            Self::Custom => "YYYY-MM-DD   YYYY-MM-DD",
            Self::Page => {
                if ru {
                    "Номер страницы"
                } else {
                    "Page number"
                }
            }
            _ => {
                if ru {
                    "Поиск…"
                } else {
                    "Search…"
                }
            }
        }
    }
}

impl App {
    pub(in crate::app) fn stats_initial(&self, m: &Menu) -> Option<String> {
        let d = &self.stats;
        match m {
            Menu::Custom => d.report.as_ref().map(|r| format!("{} {}", r.from, r.to)),
            Menu::Search => Some(d.query.search.clone()),
            Menu::Page => Some((d.query.page + 1).to_string()),
            _ => None,
        }
    }
    pub(in crate::app) fn typed_statistics(&self, action: &Action) -> Option<Action> {
        let popup = self.popup.as_ref()?;
        let menu = match (&popup.kind, action) {
            (Panel::Stats(menu @ Menu::Search), Action::Stats(Op::Search(_))) | (Panel::Stats(menu @ Menu::Custom), Action::Stats(Op::Date(_))) | (Panel::Stats(menu @ Menu::Page), Action::Stats(Op::Page(_))) => menu,
            _ => return None,
        };
        self.stats_entries(menu.clone(), &popup.editor.draft.text).into_iter().next().map(|item| item.action)
    }
    pub(in crate::app) fn stats_entries(&self, m: Menu, input: &str) -> Vec<Item> {
        let ru = self.lang().0;
        let say = |en, ru_text| if ru { ru_text } else { en };
        let d = &self.stats;
        let q = &d.query;
        let r = d.report.as_ref();
        let mut rows = Vec::new();
        let mut push = |name: String, op: Op, checked| {
            let mut item = Item::new(name, Action::Stats(op));
            item.checked = checked;
            rows.push(item);
        };
        match m {
            Menu::Trends => return self.trend_entries(),
            Menu::Dates => {
                for range in [Period::Today, Period::Yesterday, Period::Hours, Period::Week, Period::Month, Period::Seven, Period::Thirty, Period::Ninety, Period::Year, Period::All] {
                    let checked = range == q.range;
                    push(period(&range, ru).into(), Op::Date(range), Some(checked));
                }
                push(say("Custom dates…", "Свой период…").into(), Op::Menu(Menu::Custom), None);
            }
            Menu::Custom => {
                let mut words = input.split_whitespace();
                if let (Some(a), Some(b), None) = (words.next(), words.next(), words.next()) {
                    push(say("Apply dates", "Применить даты").into(), Op::Date(Period::Custom(a.into(), b.into())), None);
                } else {
                    rows.push(Item::new(m.hint(ru), Action::Disabled));
                }
            }
            Menu::Search => push(say("Find", "Найти").into(), Op::Search(input.trim().chars().take(256).collect()), None),
            Menu::Page => {
                let last = r.map_or(1, |r| r.history_count.div_ceil(q.limit()).max(1));
                if let Ok(n) = input.trim().parse::<usize>() {
                    push(format!("{} {}", say("Go to page", "На страницу"), n.clamp(1, last)), Op::Page(n.clamp(1, last) - 1), None);
                } else {
                    rows.push(Item::new(format!("1 – {last}"), Action::Disabled));
                }
            }
            Menu::Size => {
                for n in [8, 16, 32, 64] {
                    push(format!("{n} {}", say("per page", "на странице")), Op::PageSize(n), Some(n == q.limit()));
                }
            }
            Menu::Filters | Menu::Group => {
                for dim in Dim::ALL {
                    if dim == Dim::Account && !r.and_then(|r| r.choices.get(&dim)).is_some_and(|s| s.iter().any(|k| !k.is_empty())) {
                        continue;
                    }
                    if m == Menu::Group {
                        if !matches!(dim, Dim::Conversation | Dim::Status) {
                            push(dimension(dim, ru).into(), Op::Group(dim), Some(dim == q.group));
                        }
                    } else {
                        let count = q.filters.get(&dim).map_or(0, BTreeSet::len);
                        let name = dimension(dim, ru);
                        push(if count > 0 { format!("{name} · {count}") } else { name.into() }, Op::Menu(Menu::Values(dim)), None);
                    }
                }
                if m == Menu::Filters {
                    push(say("Reset filters", "Сбросить фильтры").into(), Op::Reset, None);
                }
            }
            Menu::Values(dim) => {
                let search = input.trim().to_lowercase();
                let projects = if dim == Dim::Project { self.projects.iter().map(|p| (p.id.0.to_string(), p.name.to_string())).collect::<HashMap<_, _>>() } else { HashMap::new() };
                let mut values = r.and_then(|r| r.choices.get(&dim)).cloned().unwrap_or_default();
                if let Some(selected) = q.filters.get(&dim) {
                    values.extend(selected.iter().cloned());
                }
                for key in values {
                    let name = projects.get(&key).cloned().unwrap_or_else(|| self.stats_name(dim, &key));
                    if !search.is_empty() && !name.to_lowercase().contains(&search) {
                        continue;
                    }
                    let checked = q.filters.get(&dim).is_some_and(|set| set.contains(&key));
                    push(name, Op::Filter(dim, key), Some(checked));
                }
                if rows.is_empty() {
                    rows.push(Item::new(self.lang().t(L::Empty), Action::Disabled));
                }
            }
            Menu::Metric => {
                for m in Metric::ALL {
                    push(metric(m, ru).into(), Op::Metric(m), Some(m == d.metric));
                }
            }
            Menu::Interval => {
                for i in [Interval::Auto, Interval::Hour, Interval::Day, Interval::Week, Interval::Month] {
                    push(interval(i, ru).into(), Op::Interval(i), Some(q.interval == i));
                }
            }
            Menu::Chart => {
                for i in 0..5 {
                    if d.metric.additive() || !matches!(i, 2 | 4) {
                        push(chart_name(i, ru).into(), Op::Chart(i), Some(i == d.chart_type));
                    }
                }
            }
            Menu::Lines => {
                for straight in [false, true] {
                    push(line_mode(straight, ru).into(), Op::Straight(straight), Some(self.settings.statistics_straight == straight));
                }
            }
            Menu::Columns => {
                for (i, title) in tables::columns(ru).into_iter().enumerate() {
                    push(title.into(), Op::Column(i), Some(!d.columns.contains(&i)));
                }
            }
            Menu::Export => {
                for (data, name) in [(Dataset::Summary, say("Overview", "Общая сводка")), (Dataset::Models, say("Models", "Модели")), (Dataset::Projects, say("Projects", "Проекты")), (Dataset::Turns, say("Turn history", "История ходов"))]
                {
                    for csv in [true, false] {
                        push(format!("{}  ·  {}", name, if csv { "CSV" } else { "JSON" }), Op::Save(data, csv), None);
                    }
                }
                push(say("Clear statistics…", "Очистить статистику…").into(), Op::Menu(Menu::Clear), None);
            }
            Menu::Clear => {
                rows.push(Item::new(say("Chat history will be kept", "История чатов сохранится"), Action::Disabled));
                rows.push(Item::new(say("Cancel", "Отмена"), Action::Dismiss));
                rows.push(Item::new(say("Clear all statistics", "Удалить всю статистику"), Action::Stats(Op::Clear)));
            }
        }
        rows
    }
}
pub(super) fn line_mode(straight: bool, ru: bool) -> &'static str {
    match (straight, ru) {
        (false, false) => "Smooth",
        (false, true) => "Плавные",
        (true, false) => "Straight",
        (true, true) => "Прямые",
    }
}
