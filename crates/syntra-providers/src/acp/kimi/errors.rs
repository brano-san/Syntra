use super::*;
use crate::diagnostic::warnings::safe_message;

pub(crate) struct Cause {
    pub text: String,
    pub reason: Option<DisconnectReason>,
}

const SIGN_IN: &str = phrase!("Kimi Code is not signed in, or the sign-in expired. Sign in to Kimi in Syntra settings.", "Вход в Kimi Code не выполнен или истёк. Войдите в Kimi в настройках Syntra.");
const OTHER_KEY: &str = phrase!(
    "The provider of the selected model rejected its key. Check the key in Kimi Code, or choose another model. The Kimi sign-in is not affected.",
    "Поставщик выбранной модели не принял ключ. Проверьте ключ в Kimi Code или выберите другую модель. Вход в Kimi при этом сохранён."
);
const NO_MODEL: &str = phrase!("The selected model is no longer configured in Kimi Code. Choose another model.", "Выбранная модель больше не настроена в Kimi Code. Выберите другую модель.");
const NO_ACCESS: &str = phrase!("Kimi refused access to the model. Check the membership and the selected model.", "Kimi не предоставила доступ к модели. Проверьте подписку и выбранную модель.");
const QUOTA: &str = phrase!("Kimi usage limit reached. Syntra did not switch to another payment source.", "Лимит использования исчерпан в Kimi. Syntra не переключилась на другой источник оплаты.");
const CREDIT: &str = phrase!("Kimi reported insufficient funds: check billing for the configured account.", "Kimi сообщила о нехватке средств: проверьте оплату настроенного аккаунта.");
const CONCURRENT: &str = phrase!("Too many requests are running on this Kimi account. Wait for other tasks to finish.", "Слишком много запросов выполняется в этом аккаунте Kimi. Дождитесь завершения других задач.");
const BUSY: &str = phrase!("Kimi Code is still working in this session. The message was not delivered.", "Kimi Code ещё работает в этой сессии. Сообщение не доставлено.");
const OCCUPIED: &str = phrase!("This session is open in another Kimi Code window. Close it there and reconnect.", "Эта сессия открыта в другом окне Kimi Code. Закройте её там и подключитесь заново.");
const STALE: &str =
    phrase!("Another Kimi Code client changed this session. Reconnect to load the current state. The message was not delivered.", "Другой клиент Kimi Code изменил эту сессию. Подключитесь заново, чтобы загрузить текущее состояние. Сообщение не доставлено.");
const OTHER_FOLDER: &str = phrase!("This Kimi Code session belongs to another folder.", "Эта сессия Kimi Code относится к другой папке.");
const NO_FOLDER: &str = phrase!("Kimi Code cannot open the project folder. Check that it still exists.", "Kimi Code не может открыть папку проекта. Проверьте, что она существует.");
const EMPTY: &str = phrase!("The model returned no answer. Nothing was resent; try again.", "Модель не вернула ответ. Повторная отправка не выполнялась, попробуйте ещё раз.");
const REFUSED: &str = phrase!("Kimi Code could not complete the request.", "Kimi Code не удалось выполнить запрос.");

pub(crate) fn explain(error: &Value, account: bool) -> Cause {
    let message = field(error, "message");
    let detail = message.split_once("Authentication required: ").or_else(|| message.split_once("Invalid request: ")).or_else(|| message.split_once("Invalid params: ")).map_or(message, |(_, detail)| detail);
    let lower = detail.to_lowercase();
    let has = |patterns: &[&str]| patterns.iter().any(|pattern| lower.contains(pattern));
    let reported = |text: &str| {
        let detail = safe_message(detail).filter(|detail| !detail.starts_with("Authentication required"));
        detail.map_or_else(|| text.to_owned(), |detail| format!("{text} {detail}"))
    };
    let lost = |reason, text: &str| Cause { text: text.to_owned(), reason: Some(reason) };
    let failed = |text: String| Cause { text, reason: None };
    match (error["code"].as_i64(), field(&error["data"], "code")) {
        (_, "session.occupied") => return lost(DisconnectReason::ProtocolError, OCCUPIED),
        (_, "session.stale") => return lost(DisconnectReason::ProtocolError, STALE),
        (_, "turn.agent_busy" | "session.fork_active_turn") => return failed(BUSY.to_owned()),
        (Some(-32002), _) => return lost(DisconnectReason::MissingHistory, HISTORY),
        (Some(-32602), _) if error["data"]["cwd"].is_string() => return failed(if error["data"]["sessionCwd"].is_string() { OTHER_FOLDER } else { NO_FOLDER }.to_owned()),
        _ => {}
    }
    if has(&["concurrent request limit"]) {
        return failed(CONCURRENT.to_owned());
    }
    if has(&["usage limit", "current quota", "extra usage"]) {
        return failed(reported(QUOTA));
    }
    if has(&["credit balance", "insufficient balance"]) {
        return failed(reported(CREDIT));
    }
    if error["code"] == -32000 {
        let access = ["does not have access", "current plan", "membership", "model"];
        return if has(&["not been resolved"]) {
            failed(NO_MODEL.to_owned())
        } else if !account {
            failed(OTHER_KEY.to_owned())
        } else if has(&access) {
            failed(reported(NO_ACCESS))
        } else {
            lost(DisconnectReason::SignedOut, SIGN_IN)
        };
    }
    let known = match field(&error["data"], "code") {
        "context.overflow" | "compaction.failed" => crate::diagnostic::cause("context window"),
        "provider.rate_limit" => crate::diagnostic::http(429),
        "provider.overloaded" => crate::diagnostic::http(503),
        "provider.connection_error" => crate::diagnostic::cause("network"),
        _ if has(&["empty response", "only thinking content"]) => Some(EMPTY),
        _ => crate::diagnostic::cause(detail),
    };
    failed(known.map_or_else(|| reported(REFUSED), str::to_owned))
}
