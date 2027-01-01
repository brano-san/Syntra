use crate::phrase;
use serde::{Deserialize, Serialize};

pub const CYBER_WARNING: &str = phrase!("Cybersecurity warning\nCodex flagged a possible cybersecurity risk.", "Предупреждение о кибербезопасности\nCodex обнаружил потенциальный риск в запросе.");
pub const CYBER_BLOCKED: &str = phrase!("Codex blocked the request\nThe request was rejected due to a possible cybersecurity risk.", "Запрос заблокирован Codex\nЗапрос отклонён из-за возможного риска для кибербезопасности.");
pub const CYBER_RESOLVED: &str = phrase!("Cybersecurity warning · Turn completed", "Предупреждение о кибербезопасности · Ход завершён");

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
    Quota,
    Billing,
    RateLimit,
    Region,
    Auth,
    Network,
    Provider,
    Session,
    Other,
}

impl FailureKind {
    pub fn classify(text: &str) -> Self {
        let text = text.to_lowercase();
        let has = |patterns: &[&str]| patterns.iter().any(|pattern| text.contains(pattern));
        if has(&["insufficient_quota", "out of credits", "no remaining credit", "credit balance is too low", "insufficient balance", "no resource package", "billing_error", "check billing", "проверьте оплату"]) {
            Self::Billing
        } else if has(&[
            "usagelimitexceeded",
            "usage_limit_reached",
            "usage_limit_exceeded",
            "usage limit reached",
            "usage limit exceeded",
            "hit your usage limit",
            "reached your usage limit",
            "quota exceeded",
            "quota exhausted",
            "exceeded your current quota",
            "лимит использования исчерпан",
            "квота исчерпана",
        ]) {
            Self::Quota
        } else if has(&[
            "unsupported_country_region_territory",
            "unsupported_country",
            "region not supported",
            "unsupported region",
            "not available in your region",
            "not available in your country",
            "country, region, or territory not supported",
            "region is not supported",
            "недоступен в этом регионе",
        ]) {
            Self::Region
        } else if has(&["rate_limit", "rate limit", "request limit", "ratelimitexceeded", "too many requests", "http 429", "status 429", "лимит запросов", "слишком много запросов"]) {
            Self::RateLimit
        } else if has(&["sign in", "authentication", "authenticate", "unauthorized", "credentials", "invalid api key", "invalid_api_key", "http 401", "status 401", "войдите заново", "данные входа", "ошибка авторизации"]) {
            Self::Auth
        } else if has(&[
            "network",
            "connection refused",
            "connection reset",
            "connection failed",
            "connection was lost",
            "failed to connect",
            "dns error",
            "stream disconnected",
            "timeout",
            "timed out",
            "did not respond in time",
            "проверьте сеть",
            "связь с провайдером",
            "не ответил вовремя",
            "ошибка сети",
        ]) {
            Self::Network
        } else if has(&["session", "resume this chat", "open this chat", "продолжить чат", "сессии"]) {
            Self::Session
        } else if has(&["provider", "codex", "claude", "service unavailable", "server error", "overloaded", "провайдер"]) {
            Self::Provider
        } else {
            Self::Other
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Billing => phrase!("Check billing", "Проверьте оплату"),
            Self::Quota => phrase!("Usage limit reached", "Лимит использования исчерпан"),
            Self::RateLimit => phrase!("Too many requests. Retry later.", "Слишком много запросов. Повторите позже."),
            Self::Region => phrase!("Service unavailable in this region", "Сервис недоступен в этом регионе"),
            Self::Auth => phrase!("Authentication failed", "Ошибка авторизации"),
            Self::Network => phrase!("Network error", "Ошибка сети"),
            Self::Provider => phrase!("Provider error", "Ошибка провайдера"),
            Self::Session => phrase!("Session error", "Ошибка сессии"),
            Self::Other => phrase!("Chat failed", "Ошибка в чате"),
        }
    }
}

pub(crate) fn generic(message: &str) -> bool {
    let text = phrase::pick(message, false);
    [
        "Codex could not finish the turn",
        "Codex reported a request error",
        "Claude Code returned an error instead of a reply",
        "Claude Code request failed",
        "The provider rejected the request",
        "Codex не смог завершить ход",
        "Codex сообщил об ошибке запроса",
        "Claude Code вернул ошибку вместо ответа",
        "Запрос к Claude Code завершился ошибкой",
        "Провайдер отклонил запрос",
    ]
    .iter()
    .any(|prefix| text.contains(prefix))
}
