use syntra_core::{failure::FailureKind, phrase};

pub(crate) mod warnings;

const AUTH: &str = phrase!("The provider rejected your credentials. Sign in again.", "Провайдер отклонил данные входа. Войдите заново.");
const ACCESS: &str = phrase!("Access denied. Check the permissions for this account.", "Доступ запрещён. Проверьте права этой учётной записи.");
const TIMEOUT: &str = phrase!("The provider did not respond in time. Check your connection and retry.", "Провайдер не ответил вовремя. Проверьте соединение и повторите попытку.");
const NETWORK: &str = phrase!("Could not stay connected to the provider. Check the network and proxy settings.", "Связь с провайдером прервалась. Проверьте сеть и настройки прокси.");
const LIMIT: &str = phrase!("Request limit reached. Check your usage and retry later.", "Достигнут лимит запросов. Проверьте расход и повторите попытку позже.");
const UNAVAILABLE: &str = phrase!("The provider is temporarily unavailable. Retry in a few minutes.", "Сервис провайдера временно недоступен. Повторите попытку через несколько минут.");
pub(crate) const MODEL: &str = phrase!("Model unavailable for this account. Choose another model.", "Модель недоступна для этой учётной записи. Выберите другую модель.");

pub(crate) fn http(status: u64) -> Option<&'static str> {
    Some(match status {
        401 => AUTH,
        403 => ACCESS,
        408 | 504 => TIMEOUT,
        413 => phrase!("The request is too large. Shorten the message or remove large attachments.", "Запрос слишком большой. Сократите сообщение или уберите крупные вложения."),
        429 => LIMIT,
        500 | 502 | 503 | 529 => UNAVAILABLE,
        _ => return None,
    })
}

pub(crate) fn cause(text: &str) -> Option<&'static str> {
    match FailureKind::classify(text) {
        FailureKind::Billing => return Some(phrase!("Check billing and account credits before continuing.", "Проверьте оплату и остаток средств перед продолжением.")),
        FailureKind::Quota => return Some(phrase!("Usage limit reached. Check usage to see when it resets.", "Лимит использования исчерпан. Проверьте время обновления в разделе лимитов.")),
        FailureKind::Region => return Some(phrase!("This service is not available in your region. Check the provider’s availability.", "Сервис недоступен в этом регионе. Проверьте список поддерживаемых регионов у провайдера.")),
        _ => {}
    }
    let text = text.to_ascii_lowercase();
    let has = |patterns: &[&str]| patterns.iter().any(|pattern| text.contains(pattern));
    Some(if has(&["contextwindowexceeded", "context_length_exceeded", "context window", "prompt is too long", "too many input tokens"]) {
        phrase!("The conversation exceeds the model’s context window. Compact the history or start a new chat.", "История не помещается в контекст модели. Сожмите историю или начните новый чат.")
    } else if has(&["invalid api key", "unauthorized", "authentication_error", "not signed in", "authentication required", "invalid_api_key", "http 401", "status 401"]) {
        AUTH
    } else if has(&["credit balance", "billing_error"]) {
        phrase!("The account has no remaining credit. Check billing or switch accounts.", "На счёте закончились средства. Проверьте оплату или смените учётную запись.")
    } else if has(&["ratelimitexceeded", "rate_limit", "rate limit", "too many requests", "http 429", "status 429"]) {
        LIMIT
    } else if has(&["serveroverloaded", "overloaded", "service unavailable", "bad gateway", "internal server error"]) {
        UNAVAILABLE
    } else if has(&["timed out", "timeout", "time out", "deadline exceeded"]) {
        TIMEOUT
    } else if has(&["httpconnectionfailed", "responsestreamconnectionfailed", "responsestreamdisconnected", "network", "connection refused", "connection reset", "stream disconnected", "dns error", "failed to connect"]) {
        NETWORK
    } else if text.contains("model") && has(&["not_found", "not found", "not available", "unavailable", "does not exist", "not supported", "unsupported", "no access"]) {
        MODEL
    } else if has(&["permission denied", "access is denied", "eacces", "operation not permitted"]) {
        phrase!("The system denied access. Check file permissions and the project folder.", "Система запретила доступ. Проверьте права на файлы и папку проекта.")
    } else if has(&["forbidden", "permission_error", "http 403", "status 403"]) {
        ACCESS
    } else if has(&["sandboxerror", "sandbox failed"]) {
        phrase!("The provider could not start the sandbox. Check the CLI installation and project permissions.", "Провайдеру не удалось запустить изолированную среду. Проверьте установку CLI и права на папку проекта.")
    } else if has(&["no space left", "disk full", "enospc"]) {
        phrase!("The disk is full. Free up space and retry.", "На диске закончилось место. Освободите место и повторите попытку.")
    } else {
        return None;
    })
}

fn stderr_has(line: &str, signal: &str) -> bool {
    let boundary = |c: char| c.is_whitespace() || ":,;!()[]{}'\"".contains(c);
    line.match_indices(signal).any(|(i, m)| {
        let rest = &line[i + m.len()..];
        line[..i].chars().next_back().is_none_or(boundary) && (rest.chars().next().is_none_or(boundary) || rest.strip_prefix('.').is_some_and(|s| s.chars().next().is_none_or(char::is_whitespace)))
    })
}

pub(crate) fn stderr_cause(stderr: &str) -> Option<&'static str> {
    let auth = ["invalid api key", "unauthorized", "authentication_error", "not signed in", "authentication required", "invalid_api_key", "http 401", "status 401"];
    let mut last = None;
    for (i, line) in stderr.lines().rev().map(str::trim).filter(|line| !line.is_empty()).enumerate() {
        let line = line.to_ascii_lowercase();
        if ["warn", "[warn", "info", "[info", "debug", "[debug", "at ", "node.js v", "(did you mean "].iter().any(|prefix| line.starts_with(prefix)) {
            continue;
        }
        if auth.iter().any(|signal| stderr_has(&line, signal)) {
            return Some(AUTH);
        }
        if i < 16 && last.is_none() {
            if matches!(line.as_str(), "{" | "}" | "},") || matches!(line.split_once(':'), Some(("errno" | "syscall" | "hostname" | "host" | "address" | "port", _))) {
                continue;
            }
            if let Some(value) = line.strip_prefix("code:") {
                let code = value.trim().trim_end_matches(',').trim_matches(['\'', '"']);
                if matches!(code, "econnrefused" | "econnreset" | "enotfound" | "etimedout") {
                    last = Some(code.to_owned());
                }
                continue;
            }
            last = Some(line);
        }
    }
    let line = last?;
    let signals = [
        "permission denied",
        "access is denied",
        "eacces",
        "operation not permitted",
        "forbidden",
        "http 403",
        "status 403",
        "rate limit exceeded",
        "too many requests",
        "http 429",
        "status 429",
        "service unavailable",
        "bad gateway",
        "internal server error",
        "connection timed out",
        "etimedout",
        "econnrefused",
        "econnreset",
        "enotfound",
        "request timed out",
        "deadline exceeded",
        "connection refused",
        "connection reset",
        "network error",
        "network is unreachable",
        "stream disconnected",
        "dns error",
        "failed to connect",
        "model not found",
        "model not available",
        "model unavailable",
        "model does not exist",
        "unsupported model",
        "prompt is too long",
        "context_length_exceeded",
        "no space left",
        "disk full",
        "enospc",
        "sandbox failed",
        "billing_error",
        "insufficient_quota",
        "credit balance is too low",
        "usage limit reached",
        "quota exceeded",
        "unsupported_country_region_territory",
        "not available in your region",
    ];
    signals.into_iter().find(|signal| stderr_has(&line, signal)).and_then(|signal| match signal {
        "etimedout" => Some(TIMEOUT),
        "econnrefused" | "econnreset" | "enotfound" => Some(NETWORK),
        _ => cause(signal),
    })
}

pub(crate) fn exit(name: &str, code: Option<i32>, cause: Option<&str>) -> String {
    let exited = phrase!("exited", "завершил работу");
    let reason = cause.unwrap_or(phrase!("Check the CLI installation and reconnect.", "Проверьте установку CLI и подключитесь заново."));
    match code {
        Some(code) => format!("{name} {exited} ({} {code}). {reason}", phrase!("code", "код")),
        None => format!("{name} {exited}. {reason}"),
    }
}

pub(crate) fn recovered() -> syntra_core::event::AgentEvent {
    syntra_core::event::AgentEvent::Notice { severity: syntra_core::event::Severity::Recovered, text: phrase!("The provider is responding again", "Провайдер снова отвечает").into(), detail: None }
}
