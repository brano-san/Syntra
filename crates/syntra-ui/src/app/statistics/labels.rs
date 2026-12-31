use super::*;
pub(super) fn metric(m: Metric, ru: bool) -> &'static str {
    use Metric::*;
    let (a, b) = match m {
        Prompts => ("User prompts", "Запросы"),
        FirstText => ("Mean first text", "До текста в среднем"),
        Tokens => ("Tokens", "Токены"),
        Input => ("Input", "Входящие"),
        Output => ("Output", "Исходящие"),
        Cached => ("Cached", "Из кеша"),
        Written => ("Cache writes", "Запись в кеш"),
        Reasoning => ("Reasoning", "Рассуждения"),
        Turns => ("Turns", "Ходы"),
        Completed => ("Completed", "Завершено"),
        Time => ("Agent time", "Время агентов"),
        Commands => ("Commands", "Команды"),
        Files => ("Modified files", "Изменено файлов"),
        Added => ("Added", "Добавлено"),
        Removed => ("Removed", "Удалено"),
        Errors => ("Error rate", "Доля ошибок"),
        Hit => ("Cache hit", "Попадание в кеш"),
        Duration => ("Mean duration", "Среднее время"),
        Tools => ("Tool time", "Инструменты"),
        Waiting => ("User wait", "Ожидание ввода"),
        Agents => ("Subagents", "Подагенты"),
    };
    if ru {
        b
    } else {
        a
    }
}
pub(in crate::app) fn menu_title(menu: &Menu, ru: bool) -> &'static str {
    let (a, b) = match menu {
        Menu::Dates | Menu::Custom => ("Period", "Период"),
        Menu::Filters => ("Filters", "Фильтры"),
        Menu::Values(dim) => return dimension(*dim, ru),
        Menu::Metric => ("Metric", "Показатель"),
        Menu::Group => ("Group by", "Группировка"),
        Menu::Interval => ("Interval", "Интервал"),
        Menu::Chart => ("Chart type", "Вид графика"),
        Menu::Export => ("Export", "Экспорт"),
        Menu::Clear => ("Clear statistics", "Очистить статистику"),
        Menu::Columns => ("Columns", "Столбцы"),
        Menu::Search => ("Search", "Поиск"),
        Menu::Lines => ("Line style", "Вид линий"),
        Menu::Page => ("Page", "Страница"),
        Menu::Size => ("Rows per page", "Строк на странице"),
        Menu::Trends => ("Trend settings", "Настройки динамики"),
    };
    if ru {
        b
    } else {
        a
    }
}
pub(super) fn dimension(d: Dim, ru: bool) -> &'static str {
    let (a, b) = match d {
        Dim::Origin => ("Initiator", "Инициатор"),
        Dim::Provider => ("Provider", "Провайдер"),
        Dim::Model => ("Model", "Модель"),
        Dim::Project => ("Project", "Проект"),
        Dim::Conversation => ("Chat", "Чат"),
        Dim::Environment => ("Environment", "Среда"),
        Dim::Effort => ("Effort", "Усилие"),
        Dim::Fast => ("Fast", "Fast"),
        Dim::Status => ("Status", "Статус"),
        Dim::Account => ("Profile", "Профиль"),
    };
    if ru {
        b
    } else {
        a
    }
}
pub(super) fn period(d: &Period, ru: bool) -> &'static str {
    let (a, b) = match d {
        Period::Today => ("Today", "Сегодня"),
        Period::Yesterday => ("Yesterday", "Вчера"),
        Period::Hours => ("Last 24 hours", "Последние 24 часа"),
        Period::Week => ("Calendar week", "Календарная неделя"),
        Period::Month => ("Calendar month", "Календарный месяц"),
        Period::Seven => ("Last 7 days", "Последние 7 дней"),
        Period::Thirty => ("Last 30 days", "Последние 30 дней"),
        Period::Ninety => ("Last 90 days", "Последние 90 дней"),
        Period::Year => ("Calendar year", "Календарный год"),
        Period::All => ("All time", "Всё время"),
        Period::Custom(..) => ("Custom range", "Свой период"),
    };
    if ru {
        b
    } else {
        a
    }
}
pub(super) fn chart_name(i: usize, ru: bool) -> &'static str {
    if ru {
        ["Линии", "Области", "С накоплением", "Столбцы", "Столбцы с накоплением"][i]
    } else {
        ["Lines", "Areas", "Stacked areas", "Bars", "Stacked bars"][i]
    }
}
pub(super) fn interval(i: Interval, ru: bool) -> &'static str {
    let (a, b) = match i {
        Interval::Auto => ("Auto", "Авто"),
        Interval::Hour => ("Hourly", "По часам"),
        Interval::Day => ("Daily", "По дням"),
        Interval::Week => ("Weekly", "По неделям"),
        Interval::Month => ("Monthly", "По месяцам"),
    };
    if ru {
        b
    } else {
        a
    }
}
pub(super) fn display(m: Metric, n: Option<f64>, ru: bool, exact: bool) -> String {
    let Some(n) = n else { return "—".into() };
    let value = if matches!(m, Metric::Hit | Metric::Errors) {
        format!("{n:.1}%")
    } else if matches!(m, Metric::Time | Metric::FirstText | Metric::Duration | Metric::Tools | Metric::Waiting) {
        if n < 1000. || exact {
            return format!("{n:.0} {}", if ru { "мс" } else { "ms" });
        }
        return crate::duration::elapsed(n as u64, ru);
    } else if exact || n < 1000. {
        let raw = format!("{n:.0}");
        let mut s = String::new();
        for (i, c) in raw.chars().enumerate() {
            if i > 0 && (raw.len() - i).is_multiple_of(3) {
                s.push(' ');
            }
            s.push(c);
        }
        s
    } else {
        let (k, en, r) = if n >= 1e9 {
            (1e9, "B", " млрд")
        } else if n >= 1e6 {
            (1e6, "M", " млн")
        } else {
            (1e3, "K", " тыс.")
        };
        format!("{:.1}{}", n / k, if ru { r } else { en })
    };
    if ru {
        value.replace('.', ",").replace("тыс,", "тыс.")
    } else {
        value
    }
}
impl App {
    pub(super) fn stats_name(&self, d: Dim, key: &str) -> String {
        let ru = self.lang().0;
        if key.is_empty() {
            return if ru { "Нет данных" } else { "Unknown" }.into();
        }
        match d {
            Dim::Project if key == "0" => self.lang().t(L::NoProject).to_owned(),
            Dim::Project => key.parse::<u64>().ok().and_then(|id| self.projects.iter().find(|p| p.id.0 == id)).map(|p| p.name.to_string()).unwrap_or_else(|| key.to_string()),
            Dim::Conversation => key.parse().ok().and_then(|n| self.chats.get(&SessionId(n))).map(|c| c.title(self.lang()).to_string()).unwrap_or_else(|| key.to_owned()),
            Dim::Provider if ProviderKind::ALL.iter().any(|p| p.label() == key && !self.settings.enabled(*p)) => format!("{key} · {}", if ru { "отключён" } else { "disabled" }),
            Dim::Origin => match (key, ru) {
                ("user", true) => "Пользователь",
                ("user", false) => "User",
                (_, true) => "Агент",
                _ => "Agent",
            }
            .into(),
            Dim::Fast => if key == "true" {
                "Fast"
            } else if ru {
                "Стандартный режим"
            } else {
                "Standard"
            }
            .into(),
            Dim::Environment if ru && key == "Local" => "Локально".into(),
            Dim::Status if ru => match key {
                "completed" => "Завершено",
                "failed" => "Ошибка",
                "interrupted" => "Остановлено",
                _ => "Нет данных",
            }
            .into(),
            _ => key.to_owned(),
        }
    }
}
