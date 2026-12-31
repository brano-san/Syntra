use super::*;

const HOME: &str = env!("CARGO_PKG_REPOSITORY");
const TAG: Option<&str> = option_env!("SYNTRA_RELEASE_TAG");

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app) enum Destination {
    Issue,
    Repository,
    Notes,
}

impl Destination {
    fn url(self, lang: Lang, version: &str) -> String {
        match self {
            Self::Repository => HOME.to_owned(),
            Self::Notes => TAG.map_or_else(|| format!("{HOME}/releases"), |tag| format!("{HOME}/releases/tag/{tag}")),
            Self::Issue => {
                let headings = if lang.0 {
                    "## Шаги для воспроизведения\n\n\n## Ожидаемое поведение\n\n\n## Фактическое поведение\n\n"
                } else {
                    "## Steps to reproduce\n\n\n## Expected behavior\n\n\n## Actual behavior\n\n"
                };
                let version = version.split(|c: char| !c.is_ascii_digit() && c != '.').next().unwrap_or_default();
                let body = format!("Syntra {}\nOS: {} {version} ({})\n\n{headings}", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH);
                let mut url = format!("{HOME}/issues/new?body=");
                for byte in body.bytes() {
                    use std::fmt::Write;
                    if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_') {
                        url.push(char::from(byte));
                    } else {
                        let _ = write!(url, "%{byte:02X}");
                    }
                }
                url
            }
        }
    }
}

impl App {
    pub(in crate::app) fn about_action(&mut self, link: Destination, copy: bool, cx: &mut dyn WindowCx) {
        if !self.popup.as_ref().is_some_and(|p| p.kind == Panel::Settings && p.entries.iter().any(|e| e.action == A::About(link, copy))) {
            return;
        }
        let url = link.url(self.lang(), &cx.os_version());
        if copy {
            if !cx.set_clipboard_text(&url) {
                self.error(if self.lang().0 { "Не удалось скопировать ссылку" } else { "Could not copy the link" });
            }
        } else {
            self.preferences.about_failure = (!cx.open_url(&url)).then_some(link);
            if self.preferences.about_failure.is_some() {
                if let Some(p) = &mut self.popup {
                    p.selected = 4;
                    p.reveal = true;
                }
            }
        }
    }

    pub(super) fn about_rows(&self) -> Vec<Item> {
        let lang = self.lang();
        let say = |en: &'static str, ru: &'static str| if lang.0 { ru } else { en };
        let mut rows = vec![
            self.update_primary(),
            Item::new(say("Report a problem", "Сообщить о проблеме"), A::About(Destination::Issue, false)).help(say("Open a draft with the Syntra version and system information", "Открыть черновик с версией Syntra и сведениями о системе")),
            Item::new(say("GitHub", "GitHub"), A::About(Destination::Repository, false)).help(say("Syntra source code", "Исходный код Syntra")),
            if TAG.is_some() {
                Item::new(say("What’s new", "Что нового"), A::About(Destination::Notes, false)).help(say("Open the changes in this version", "Открыть список изменений в этой версии"))
            } else {
                Item::new(say("All releases", "Все выпуски"), A::About(Destination::Notes, false)).help(say("Development build · Browse release notes", "Сборка для разработки · Открыть список выпусков"))
            },
        ];
        if let Some(link) = self.preferences.about_failure {
            rows.push(Item::new(say("Could not open the browser", "Не удалось открыть браузер"), A::About(link, true)).value(say("Copy link", "Скопировать ссылку")));
        }
        rows.extend(self.update_rows());
        rows
    }
}

#[cfg(test)]
mod tests;
