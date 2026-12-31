use std::collections::VecDeque;
use syntra_core::event::{AgentEvent, Severity};
use syntra_core::phrase;

#[cfg(test)]
mod tests;

#[derive(Default)]
pub(crate) struct Recent(VecDeque<AgentEvent>);

impl Recent {
    pub fn repeated(&mut self, event: &AgentEvent) -> bool {
        if self.0.contains(event) {
            return true;
        }
        if self.0.len() == 8 {
            self.0.pop_front();
        }
        self.0.push_back(event.clone());
        false
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

fn safe_word(word: &str) -> bool {
    if matches!(word.trim_end_matches(['.', ',', ')']), "https://chatgpt.com/cyber" | "https://help.openai.com" | "https://help.openai.com/") {
        return true;
    }
    let digits = word.bytes().filter(u8::is_ascii_digit).count();
    word.len() <= 72 && (!word.is_ascii() || word.len() <= 32) && digits <= 6 && (digits == 0 || word.len() <= 12 || !word.bytes().any(|c| c.is_ascii_alphabetic())) && word.chars().all(|ch| ch.is_alphanumeric() || ".,?!()'’-:;".contains(ch))
}

pub(crate) fn safe_message(text: &str) -> Option<String> {
    filter_message(text, false)
}

fn filter_message(text: &str, settings: bool) -> Option<String> {
    let text = text.trim();
    if !(6..=1024).contains(&text.len()) || crate::credential(text) || !text.contains(' ') || text.contains(|ch: char| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t')) {
        return None;
    }
    let lower = text.to_lowercase();
    let sensitive = [
        "otp",
        "passcode",
        "verification code",
        "security code",
        "single use",
        "one time",
        "one-time",
        "2fa",
        "mfa",
        "pin:",
        "cookie",
        "код подтвержден",
        "код безопасност",
        "код входа",
        "одноразов",
        "пароль",
        "секрет",
        "токен",
        "ключ доступа",
        "private",
        "secret",
        "token",
        "bearer",
        "key:",
        "key ",
        "password",
        "basic ",
        "eyj",
        "sk-",
        "ghp-",
        "gho-",
        "auth",
        "api key",
        "apikey",
        "credential",
        "passwd",
        "passphrase",
        "session id",
        "signed",
        "header",
        "signature",
        "pin code",
        "access key",
    ];
    let allowed = |word: &str| {
        safe_word(word)
            || settings
                && matches!(
                    word.trim_matches(['`', '\'', '"', ',', '.', ':']),
                    "model" | "model_reasoning_effort" | "model_provider" | "approval_policy" | "sandbox_mode" | "network_access" | "mcp_servers" | "web_search" | "default_mode_request_user_input" | "config.toml" | "AGENTS.md" | "CLAUDE.md" | "settings.json"
                )
    };
    if sensitive.iter().any(|s| lower.contains(s)) || !text.split_whitespace().all(allowed) {
        return None;
    }
    Some(text.split_whitespace().collect::<Vec<_>>().join(" "))
}

pub(crate) fn warning_prefix(text: &str) -> Option<String> {
    if text.len() > 4096 || text.contains(['\u{1e}', '\u{1f}']) {
        return None;
    }
    let end = text.find(". ").map(|i| i + 1).or_else(|| text.find(['\n', '\r'])).or_else(|| text.find(": "))?;
    filter_message(&text[..end], true)
}

pub(crate) fn readable(text: &str) -> Option<String> {
    if text.len() > 4096 || text.contains(['\u{1e}', '\u{1f}']) {
        return None;
    }
    if let Some(clean) = filter_message(text, true) {
        return Some(clean);
    }
    if !text.contains(". ") && !text.contains("://") {
        let path = text.split_whitespace().find(|word| {
            let path = word.trim_start_matches(['`', '\'', '"']);
            path.starts_with('/') || path.starts_with("~/") || path.starts_with("\\\\") || matches!(path.as_bytes().get(1..3), Some(b":\\" | b":/"))
        });
        if let Some((before, _)) = path.and_then(|word| text.split_once(word)) {
            if let Some(summary) = filter_message(before.trim_end_matches([' ', ':']), true) {
                return Some(format!("{summary} …"));
            }
        }
    }
    warning_prefix(text)
}

pub(crate) fn explanation(text: &str) -> Option<&'static str> {
    let lower = text.to_ascii_lowercase();
    let has = |terms: &[&str]| terms.iter().any(|term| lower.contains(term));
    if has(&["invalid value", "unknown variant", "invalid type"]) && lower.contains("model_reasoning_effort") {
        return Some(phrase!("Invalid model_reasoning_effort. Select a reasoning effort supported by this model.", "Неверное значение model_reasoning_effort. Выберите уровень усилия, который поддерживает модель."));
    }
    if has(&["project instructions were skipped", "project rules were skipped", "skipped project instructions"]) {
        return Some(phrase!("Some project instructions were skipped. Check which rules the agent loaded.", "Агент пропустил часть инструкций проекта. Проверьте, какие правила он загрузил."));
    }
    if has(&["etimedout", "econnreset", "econnrefused", "enotfound", "eai_again"]) {
        return Some(phrase!("Could not reach the service. Check the server address, network and proxy settings.", "Не удалось связаться с сервисом. Проверьте адрес сервера, сеть и параметры прокси."));
    }
    if has(&["mcp server", "mcp client", "mcp startup"]) && has(&["failed", "timed out", "timeout", "could not", "unavailable"]) {
        return Some(phrase!("An MCP server did not start. Check its command and connection settings before using its tools.", "Сервер MCP не запустился. Перед использованием его инструментов проверьте команду запуска и параметры подключения."));
    }
    if has(&["context window", "context limit"]) && has(&["approaching", "nearly", "remaining", "almost"]) {
        return Some(phrase!("The context window is nearly full. Compact the chat or start a new one.", "Окно контекста почти заполнено. Сожмите историю или начните новый чат."));
    }
    if has(&["unknown config key", "unknown configuration key", "unrecognized config key", "unknown field", "unrecognized option"]) {
        return Some(phrase!("The CLI does not recognize this setting. Check its spelling and whether your CLI version supports it.", "CLI не распознал настройку. Проверьте её название и поддержку в установленной версии CLI."));
    }
    if has(&["invalid toml", "toml parse error", "invalid json", "failed to parse config"]) {
        return Some(phrase!("The CLI could not parse the configuration. Correct the syntax and reload the session.", "CLI не смог прочитать настройки. Исправьте синтаксис файла и перезапустите сеанс."));
    }
    if has(&["context window", "network", "rate limit"]) && !has(&["exceeded", "reached", "failed", "lost", "disconnected", "error", "unavailable", "refused"]) {
        return None;
    }
    super::cause(text)
}

pub(crate) fn notice(provider: &str, title: Option<&str>, message: &str, guidance: Option<&str>, confidential: bool) -> AgentEvent {
    let source = if confidential { "" } else { message };
    let original = readable(source);
    let guidance = if confidential { None } else { guidance.and_then(readable) };
    let reason = explanation(source);
    let summary = title.or(reason).or(original.as_deref()).or(guidance.as_deref()).unwrap_or({
        if confidential {
            phrase!("Warning text hidden after confidential input.", "Текст предупреждения скрыт после ввода конфиденциальных данных.")
        } else if source.is_empty() {
            phrase!("The CLI sent a warning without a description.", "CLI прислал предупреждение без описания.")
        } else {
            phrase!("The warning contains text that cannot be displayed safely.", "Текст предупреждения не удалось безопасно показать.")
        }
    });
    let text = format!("{provider} · {summary}");
    let mut details = Vec::new();
    for line in [reason, original.as_deref(), guidance.as_deref()].into_iter().flatten() {
        if line != summary && !details.contains(&line) {
            details.push(line);
        }
    }
    AgentEvent::Notice { severity: Severity::Warning, text, detail: (!details.is_empty()).then(|| details.join("\n")) }
}

pub(crate) fn retry(provider: &str, status: Option<u64>, reason: Option<&str>, attempt: Option<u64>, delay_ms: Option<u64>) -> AgentEvent {
    let status = status.filter(|n| (400..=599).contains(n));
    let reason = reason.filter(|s| !s.is_empty());
    let lower = reason.unwrap_or_default().to_ascii_lowercase();
    let has = |parts: &[&str]| parts.iter().any(|s| lower.contains(s));
    let connection = has(&["network_error", "connection_error", "connection refused", "connection reset", "httpconnectionfailed", "stream disconnected", "stream closed", "responsestreamdisconnected", "dns error"]);
    let cause = match status {
        Some(429) => Some(phrase!("Request rate limited", "Ограничена частота запросов")),
        Some(408 | 504) => Some(phrase!("Response timed out", "Истекло время ожидания ответа")),
        Some(529) => Some(phrase!("Service overloaded", "Сервис перегружен")),
        Some(500..=599) => Some(phrase!("Server error", "Ошибка сервера")),
        Some(401) => Some(phrase!("Authentication failed", "Ошибка входа")),
        Some(403) => Some(phrase!("Access denied", "Доступ запрещён")),
        _ if has(&["overloaded", "overload_error"]) => Some(phrase!("Service overloaded", "Сервис перегружен")),
        _ if has(&["rate_limit", "rate limit", "too many requests"]) => Some(phrase!("Request rate limited", "Ограничена частота запросов")),
        _ if has(&["timeout", "timed out", "deadline exceeded"]) => Some(phrase!("Response timed out", "Истекло время ожидания ответа")),
        _ if connection => Some(phrase!("Connection interrupted", "Соединение прервано")),
        _ => None,
    };
    let mut text = format!("{provider} · {}", phrase!("Retrying the request", "Повтор запроса"));
    if let Some(status) = status {
        text.push_str(&format!(" · HTTP {status}"));
    }
    if let Some(cause) = cause {
        text.push_str(&format!(" · {cause}"));
    }
    let mut details = Vec::new();
    if let Some(n) = attempt.filter(|n| (1..=9999).contains(n)) {
        details.push(format!("{} {n}", phrase!("Retry", "Попытка")));
    }
    if let Some(ms) = delay_ms.filter(|ms| *ms <= 86_400_000) {
        let delay = phrase!("Delay", "Задержка");
        if ms >= 1000 && ms.is_multiple_of(1000) {
            details.push(format!("{delay} {} {}", ms / 1000, phrase!("s", "с")));
        } else {
            details.push(format!("{delay} {ms} {}", phrase!("ms", "мс")));
        }
    }
    if connection && status.is_none() {
        details.push(phrase!("If the connection keeps dropping, check the network and proxy settings.", "Если связь постоянно прерывается, проверьте сеть и настройки прокси.").into());
    } else if let Some(detail) = reason.and_then(readable) {
        details.push(detail);
    } else if status.is_none() && cause.is_none() {
        details.push(phrase!("The CLI did not provide a readable reason. Wait for the retry to finish before sending again.", "CLI не передал доступную причину. Дождитесь результата повторной попытки перед новой отправкой.").into());
    }
    AgentEvent::Notice { severity: Severity::Warning, text, detail: (!details.is_empty()).then(|| details.join(" · ")) }
}
