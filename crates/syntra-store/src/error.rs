use crate::{Error, TargetMismatch};
use rusqlite::ErrorCode;
use std::{fmt, io::ErrorKind};
use syntra_core::phrase;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Busy => phrase!("The history queue is full. Wait for pending saves to finish.", "Очередь истории заполнена. Дождитесь окончания записи."),
            Self::Closed => phrase!("The history service stopped. Copy unsaved text before restarting Syntra.", "Служба истории остановилась. Скопируйте несохранённый текст и перезапустите Syntra."),
            Self::Cancelled => phrase!("History request cancelled", "Запрос к истории отменён"),
            Self::Locked => phrase!("Syntra is already running. Switch to its window.", "Syntra уже запущен. Переключитесь на его окно."),
            Self::NewerSchema(version) => return write!(f, "{} {version}. {}", phrase!("History format", "Формат истории"), phrase!("Update Syntra to open this database.", "Обновите Syntra, чтобы открыть эту базу.")),
            Self::Damaged(path) => {
                if let Some(name) = path.file_name().and_then(|n| n.to_str()).filter(|n| !n.chars().any(char::is_control) && n.contains(".damaged.")) {
                    return write!(
                        f,
                        "{} {name}. {}",
                        phrase!("Damaged history saved in", "Повреждённая история сохранена в файле"),
                        phrase!("See Settings → Diagnostics. Restore history from a backup.", "Откройте настройки → Диагностика. Восстановите историю из резервной копии.")
                    );
                }
                phrase!("Syntra set aside the damaged database. Restore history from a backup.", "Syntra сохранила повреждённую базу отдельно. Восстановите историю из резервной копии.")
            }
            Self::InvalidSchema => phrase!("Invalid history schema version. Restore a compatible backup.", "Неверная версия базы истории. Восстановите совместимую резервную копию."),
            Self::WalUnavailable => phrase!("The history folder does not support SQLite WAL. Use a writable local folder.", "В папке истории не удалось включить журнал SQLite WAL. Выберите локальную папку с правом записи."),
            Self::BackupNameExhausted => phrase!("No free name for a history copy. Move older backup copies to another folder.", "Все имена для копий истории заняты. Перенесите старые копии в другую папку."),
            Self::Missing => phrase!("The history record no longer exists. Reopen the chat list.", "Записи больше нет в истории. Откройте список чатов заново."),
            Self::Trashed => phrase!("This chat was deleted. Choose another chat.", "Чат удалён. Выберите другой чат."),
            Self::AlreadyBound => phrase!("This chat is linked to another conversation. Open the original chat.", "Чат уже связан с другой беседой. Откройте исходный чат."),
            Self::TargetMismatch(reason) => match reason {
                TargetMismatch::Registration => phrase!("The WSL registration changed. Open the project in its original distribution.", "Регистрация WSL изменилась. Откройте проект в исходном дистрибутиве."),
                TargetMismatch::System => phrase!("The operating system changed. Select the original environment.", "Операционная система изменилась. Выберите исходную среду."),
                TargetMismatch::User => phrase!("The system user changed. Sign in as the original user.", "Изменился системный пользователь. Войдите под исходной учётной записью."),
                TargetMismatch::Home => phrase!("The home folder changed. Restore the original environment or start a new chat.", "Домашняя папка изменилась. Верните исходную среду или начните новый чат."),
            },
            Self::TooLarge => phrase!("The record exceeds the history limit. Reduce the amount of data.", "Запись превышает лимит истории. Уменьшите объём данных."),
            Self::DuplicateMessage => phrase!("This message was already recorded. No duplicate was sent. Check the chat.", "Сообщение уже записано. Повторной отправки не было. Проверьте чат."),
            Self::Revision { .. } => phrase!("The stored chat revision changed. Back up your draft and reopen the chat.", "Версия чата в истории изменилась. Скопируйте черновик и заново откройте чат."),
            Self::InvalidPatch => phrase!("A change does not match the saved chat. Reopen the chat to reload history.", "Изменение не соответствует сохранённому чату. Откройте чат заново, чтобы перечитать историю."),
            Self::UnsupportedBody(_) => phrase!("This message uses an unsupported format. Update Syntra.", "Формат сообщения не поддерживается. Обновите Syntra."),
            Self::Database(error) => database(error),
            Self::Io(error) => history_file(error.kind()),
            Self::Layout(error) => return error.fmt(f),
            Self::InvalidData | Self::Codec(_) | Self::Record(_) => phrase!("Syntra cannot decode a history record. Check the app version and your backup.", "Не удалось прочитать запись истории. Проверьте версию Syntra и резервную копию."),
        })
    }
}

fn database(error: &rusqlite::Error) -> &'static str {
    match error.sqlite_error_code() {
        Some(ErrorCode::DiskFull) => no_space(),
        Some(ErrorCode::PermissionDenied | ErrorCode::AuthorizationForStatementDenied) => access(),
        Some(ErrorCode::ReadOnly) => read_only(),
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked | ErrorCode::FileLockingProtocolFailed) => {
            phrase!("The history database is locked. Close other programs using it and try again.", "База истории заблокирована. Закройте другие программы, которые её используют, и повторите попытку.")
        }
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => phrase!("The history database is damaged or unreadable. Restore a valid backup.", "База истории повреждена или имеет неверный формат. Восстановите исправную копию."),
        Some(ErrorCode::CannotOpen) => phrase!("Cannot open the history database. Check that the folder exists and is writable.", "Не удалось открыть базу истории. Проверьте, что папка существует и доступна для записи."),
        Some(ErrorCode::OutOfMemory) => phrase!("Not enough memory to process history. Close unused apps.", "Для обработки истории не хватает памяти. Закройте ненужные приложения."),
        Some(ErrorCode::TooBig) => phrase!("The record exceeds the database size limit. Shorten it or remove attachments.", "Запись превышает лимит базы. Сократите текст или уберите вложения."),
        Some(ErrorCode::SystemIoFailure) => storage_device(),
        Some(ErrorCode::ConstraintViolation) => phrase!("This change conflicts with a saved record. Reopen the project to refresh its data.", "Изменение конфликтует с сохранённой записью. Откройте проект заново, чтобы обновить данные."),
        Some(ErrorCode::OperationAborted | ErrorCode::OperationInterrupted) => phrase!("The database operation was interrupted. Check the chat for unsaved changes.", "Операция с базой прервана. Проверьте, сохранились ли изменения чата."),
        _ if matches!(error, rusqlite::Error::QueryReturnedNoRows) => phrase!("The requested history entry is missing. Reopen the chat.", "Запись истории не найдена. Откройте чат заново."),
        _ => phrase!("SQLite could not process the history request. Copy unsaved text and restart Syntra.", "SQLite не удалось обработать запрос к истории. Скопируйте несохранённый текст и перезапустите Syntra."),
    }
}

fn history_file(kind: ErrorKind) -> &'static str {
    match kind {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => no_space(),
        ErrorKind::ReadOnlyFilesystem => read_only(),
        ErrorKind::PermissionDenied => access(),
        ErrorKind::NotFound | ErrorKind::NotADirectory => phrase!("History folder not found. Check the profile location and drive connection.", "Папка истории не найдена. Проверьте расположение профиля и подключение диска."),
        ErrorKind::AlreadyExists | ErrorKind::IsADirectory => phrase!("A file or folder blocks the history location. Check the profile folder.", "Имя для файла истории уже занято. Проверьте содержимое папки профиля."),
        ErrorKind::InvalidInput | ErrorKind::InvalidFilename => phrase!("Invalid history file name. Choose a shorter local profile path.", "Недопустимое имя файла истории. Выберите более короткий локальный путь к профилю."),
        _ => storage_device(),
    }
}

fn no_space() -> &'static str {
    phrase!("Not enough space for history. Free space on the profile drive.", "Не хватает места для истории. Освободите место на диске с профилем.")
}

fn access() -> &'static str {
    phrase!("Access to history denied. Check read and write permissions on the profile folder.", "Нет доступа к истории. Проверьте права на чтение и запись в папке профиля.")
}

fn read_only() -> &'static str {
    phrase!("History is read-only. Check write permissions on the database and its folder.", "История доступна только для чтения. Проверьте права на запись в базу и её папку.")
}

fn storage_device() -> &'static str {
    phrase!("Cannot access history files. Check the drive connection and available space.", "Не удалось обратиться к файлам истории. Проверьте подключение диска и свободное место.")
}

#[cfg(test)]
mod tests;
