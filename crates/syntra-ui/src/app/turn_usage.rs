use super::*;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Report {
    Loading,
    Missing,
    Ready(Arc<TurnUsage>),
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

impl App {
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
        let l = self.lang();
        let say = |en, ru| if l.0 { ru } else { en };
        let close = Item::new(l.t(L::Close), Action::Dismiss);
        let Some(c) = self.chats.get(&id) else { return vec![close] };
        let provider = c.meta.provider.label();
        let mut rows = vec![Item::new(format!("{provider} · {}", l.target(&c.meta.root.target)), Action::Disabled).decor(Decor::Heading)];
        match report {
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
