use super::*;
use crate::transcript::metrics::{compact, decimal};
use syntra_core::transcript::TurnSummary;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Report {
    Loading,
    Missing,
    Ready(Arc<TurnUsage>),
    Detailed(Arc<Details>),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Details {
    provider: ProviderKind,
    target: Target,
    summary: Arc<TurnSummary>,
}

fn formatted(value: u64) -> String {
    let digits = value.to_string();
    let mut result = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            result.push('\u{202f}')
        }
        result.push(c);
    }
    result
}

fn source(usage: &TurnUsage, ru: bool) -> Item {
    let text = match (usage.usage_source, ru) {
        (Some(UsageSource::ModelTotals), true) => "Итог по всем моделям",
        (Some(UsageSource::ModelTotals), false) => "Total across all models",
        (Some(UsageSource::Mixed), true) => "Часть данных только по основному агенту",
        (Some(UsageSource::Mixed), false) => "Some results cover only the main agent",
        (_, true) => "Только основной агент",
        (_, false) => "Main agent only",
    };
    Item::new(text, Action::Disabled).decor(Decor::Footnote)
}

impl App {
    pub(super) fn show_turn_metrics(&mut self, session: SessionId, block: BlockId, provider: ProviderKind, target: &Target, summary: Arc<TurnSummary>, anchor: Rect) {
        let report = Report::Detailed(Arc::new(Details { provider, target: target.clone(), summary }));
        self.show(Panel::TurnUsage(session, block, report), anchor);
    }

    pub(super) fn turn_usage(&mut self, request: u64, usage: Option<TurnUsage>) {
        let Some(p) = self.popup.as_mut().filter(|p| p.field == request) else { return };
        let Panel::TurnUsage(_, _, report) = &mut p.kind else { return };
        if *report != Report::Loading {
            return;
        }
        *report = usage.map_or(Report::Missing, |u| Report::Ready(Arc::new(u)));
        self.refresh_choices();
    }

    pub(super) fn turn_usage_rows(&self, id: SessionId, block: BlockId, report: Report) -> Vec<Item> {
        if let Report::Detailed(details) = &report {
            let copied = self.chats.get(&id).and_then(|c| c.meta.history.branch.as_ref()).is_some_and(|point| block.0 < point.messages);
            return details.rows(self.lang(), &self.zone, copied);
        }
        let l = self.lang();
        let say = |en, ru| if l.0 { ru } else { en };
        let close = Item::new(l.t(L::Close), Action::Dismiss);
        let Some(c) = self.chats.get(&id) else { return vec![close] };
        let provider = c.meta.provider.label();
        let mut rows = vec![Item::new(format!("{provider} · {}", l.target(&c.meta.root.target)), Action::Disabled).decor(Decor::Heading)];
        match report {
            Report::Detailed(_) => {}
            Report::Loading => rows.push(Item::new(l.t(L::Loading), Action::Disabled)),
            Report::Missing => rows.push(Item::new(say("No saved usage for this turn.", "Нет сохранённых данных о расходе за этот ход."), Action::Disabled)),
            Report::Ready(u) => {
                let counter = |name: &str, n: Option<u64>| Item::new(name, Action::Disabled).value(&n.map_or_else(|| "—".into(), formatted));
                rows.push(counter(say("Input tokens", "Входные токены"), u.input));
                if u.cached_input.is_some_and(|n| n > 0) {
                    rows.push(counter(say("Included from cache", "В том числе из кеша"), u.cached_input));
                }
                if u.cache_write.is_some_and(|n| n > 0) {
                    rows.push(counter(say("Included in cache writes", "Из них записано в кеш"), u.cache_write));
                }
                rows.push(counter(say("Output tokens", "Выходные токены"), u.output));
                if c.meta.provider == ProviderKind::Claude || c.meta.provider == ProviderKind::ZCode && u.usage_source.is_some() {
                    if u.main_agent_tokens.is_some() {
                        rows.push(counter(say("Main agent", "Основной агент"), u.main_agent_tokens));
                    }
                    rows.push(source(&u, l.0));
                }
                if u.partial {
                    rows.push(Item::new(say("Some counters are unavailable.", "Часть счётчиков недоступна."), Action::Disabled).decor(Decor::Footnote));
                }
                if let Some(micros) = u.api_list_usd_micros.filter(|_| c.meta.provider == ProviderKind::Claude && !u.partial) {
                    let decimal = if l.0 { ',' } else { '.' };
                    let price = format!("{}{decimal}{:06} USD", micros / 1_000_000, micros % 1_000_000);
                    rows.push(Item::new(say("API list price estimate", "Оценка по тарифу API"), Action::Disabled).value(&price));
                }
                if c.meta.history.branch.as_ref().is_some_and(|point| block.0 < point.messages) {
                    rows.push(Item::new(say("Usage recorded in the source chat.", "Расход зафиксирован в исходном чате."), Action::Disabled).decor(Decor::Footnote));
                }
            }
        }
        rows.push(close);
        rows
    }
}

impl Details {
    fn rows(&self, language: Lang, zone: &crate::zone::Zone, copied: bool) -> Vec<Item> {
        let ru = language.0;
        let s = &self.summary;
        let say = |en, russian| if ru { russian } else { en };
        let heading = |label: &str| Item::new(label, Action::Disabled).decor(Decor::Heading);
        let metric = |name: &str, value: String| Item::new(name, Action::Disabled).value(&value).decor(Decor::Metric);
        let duration = |ms: u64| if ms < 1000 { format!("{ms} {}", say("ms", "мс")) } else { crate::duration::elapsed(ms, ru) };
        let millis = |ms: u64| format!("{} {}", formatted(ms), say("ms", "мс"));
        let stamp = |ms: i64| {
            let (_, full) = crate::transcript::stamp(ms, zone.offset(ms), ru);
            let date = full.split_once(" UTC").map_or(full.as_str(), |(text, _)| text);
            format!("{date}:{:02}.{:03}", ms.div_euclid(1000).rem_euclid(60), ms.rem_euclid(1000))
        };
        let provider = self.provider.label();
        let mut rows = vec![Item::new(format!("{provider} · {}", language.target(&self.target)), Action::Disabled).decor(Decor::Footnote)];
        let mut config = [s.model.clone(), s.effort.clone()].into_iter().flatten().collect::<Vec<_>>();
        if let Some(fast) = s.fast {
            config.push(if fast { "Fast".into() } else { say("Standard", "Стандартный режим").into() });
        }
        if !config.is_empty() {
            rows.push(heading(&config.join(" · ")));
        }
        let mut exact = Vec::new();
        let mut copy_tokens = Vec::new();
        if let Some(usage) = s.usage {
            rows.push(heading(say("Tokens", "Токены")));
            let counts = [
                (say("Total", "Всего"), usage.token_count()),
                (say("Main agent", "Основной агент"), usage.main_agent_tokens),
                (say("Input", "Входящие"), usage.input),
                (say("From cache", "Из кеша"), usage.cached_input),
                (say("Written to cache", "Записано в кеш"), usage.cache_write),
                (say("Output", "Исходящие"), usage.output),
                (say("Reasoning", "Рассуждения"), usage.reasoning),
            ];
            for (name, value) in counts {
                if let Some(n) = value {
                    let label = format!("{name} · {}", formatted(n));
                    rows.push(metric(name, compact(n, ru)).tip(label));
                    exact.push((name, n));
                    copy_tokens.push(format!("{name}\t{n}"));
                }
            }
            if self.provider == ProviderKind::Claude || self.provider == ProviderKind::ZCode && usage.usage_source.is_some() {
                rows.push(source(&usage, ru));
            }
            if let Some(hit) = usage.hit_rate() {
                rows.push(metric(say("Cache hit", "Попадание в кеш"), format!("{}%", decimal(hit, ru))));
            }
            if usage.partial {
                rows.push(Item::new(say("Partial provider data", "Неполные данные провайдера"), Action::Disabled).decor(Decor::Footnote));
            }
        }
        if s.started_ms > 0 && s.ended_ms >= s.started_ms {
            let ms = s.ended_ms.abs_diff(s.started_ms);
            rows.push(heading(say("Time", "Время")));
            rows.push(metric(say("Duration", "Длительность"), duration(ms)).tip(millis(ms)));
            if let Some(t) = s.first_text_ms {
                rows.push(metric(say("Time to first text", "До первого текста"), duration(t)).tip(millis(t)));
            }
            if let Some(t) = s.tool_ms {
                rows.push(metric(say("Tools active", "Работа инструментов"), duration(t)).tip(millis(t)));
            }
            if let Some(t) = s.wait_ms {
                rows.push(metric(say("Awaiting decisions", "Ожидание решений"), duration(t)).tip(millis(t)));
            }
            rows.push(metric(say("Started", "Начало"), stamp(s.started_ms)).tip(crate::transcript::stamp(s.started_ms, zone.offset(s.started_ms), ru).1));
            rows.push(metric(say("Finished", "Окончание"), stamp(s.ended_ms)).tip(crate::transcript::stamp(s.ended_ms, zone.offset(s.ended_ms), ru).1));
            if let Some(n) = s.usage.filter(|u| !u.partial && ms > 0).and_then(|u| u.output) {
                let speed = decimal(n as f64 * 1000. / ms as f64, ru);
                rows.push(metric(say("Output over entire turn", "Выход за весь ход"), format!("{speed} {}", say("tok/s", "ток/с"))).tip(say("Includes tools and waiting time", "С учётом инструментов и ожидания")));
            }
        }
        let activity = [
            (say("Tool calls", "Вызовы инструментов"), s.tools),
            (say("Commands", "Команды"), (s.commands > 0).then_some(s.commands)),
            (say("Succeeded", "Успешные"), (s.succeeded > 0).then_some(s.succeeded)),
            (say("Failed or denied", "С ошибкой или отклонены"), (s.failed > 0).then_some(s.failed)),
            (say("Files read", "Прочитано файлов"), s.reads),
            (say("Images viewed", "Просмотрено изображений"), s.images),
            (say("Subagents", "Подагенты"), s.agents),
            (say("Subagents completed", "Завершено подагентов"), s.completed_agents),
            (say("Files modified", "Изменено файлов"), s.files),
        ];
        if activity.iter().any(|(_, n)| n.is_some()) || s.added > 0 || s.removed > 0 {
            rows.push(heading(say("Activity", "Активность")));
            for (name, n) in activity {
                if let Some(count) = n {
                    rows.push(metric(name, formatted(u64::from(count))));
                }
            }
            if s.added > 0 || s.removed > 0 {
                rows.push(metric(say("Lines across edits", "Строки по всем правкам"), format!("+{}  −{}", formatted(s.added), formatted(s.removed))));
            }
        }
        if copied {
            rows.push(Item::new(say("Recorded in the source chat", "Записано в исходном чате"), Action::Disabled).decor(Decor::Footnote));
        }
        let text = rows.iter().map(|r| if let Some((_, n)) = exact.iter().find(|(name, _)| *name == r.name) { format!("{}\t{n}", r.name) } else { r.value.as_ref().map_or_else(|| r.name.clone(), |value| format!("{}\t{value}", r.name)) }).collect::<Vec<_>>().join("\n");
        let mut actions = vec![Item::new(say("Copy statistics", "Копировать статистику"), Action::CopyCommand(text))];
        if !copy_tokens.is_empty() {
            actions.push(Item::new(say("Copy exact token counts", "Копировать точные числа токенов"), Action::CopyCommand(copy_tokens.join("\n"))));
        }
        actions.extend(rows);
        actions
    }
}
