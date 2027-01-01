use super::*;

#[derive(Default)]
pub struct Inventory {
    pub tools: Option<Vec<String>>,
    pub skills: Option<Vec<String>>,
    pub mcp: Option<Vec<(String, String)>>,
}

#[derive(Clone, Copy)]
pub(super) enum Item {
    Tools,
    Skills,
    Mcp,
}

impl Item {
    pub const ALL: [Self; 3] = [Self::Tools, Self::Skills, Self::Mcp];

    pub fn path(self) -> &'static str {
        match self {
            Self::Tools => "/experimental/tool/ids",
            Self::Skills => "/skill",
            Self::Mcp => "/mcp",
        }
    }
}

impl Inventory {
    pub(super) fn add(&mut self, item: Item, status: u16, body: &Value) {
        if status != 200 {
            return;
        }
        match item {
            Item::Tools | Item::Skills => {
                let Some(rows) = body.as_array() else { return };
                let names = rows
                    .iter()
                    .filter_map(|row| match item {
                        Item::Tools => row.as_str().filter(|s| *s != "invalid"),
                        _ => row["name"].as_str(),
                    })
                    .filter(|name| catalog::clean(name))
                    .take(128)
                    .map(String::from)
                    .collect::<std::collections::BTreeSet<_>>();
                let names = Some(names.into_iter().collect());
                match item {
                    Item::Tools => self.tools = names,
                    _ => self.skills = names,
                }
            }
            Item::Mcp => {
                let Some(rows) = body.as_object() else { return };
                self.mcp = Some(
                    rows.iter()
                        .filter(|(k, _)| catalog::clean(k))
                        .take(128)
                        .map(|(k, v)| {
                            let label = match v["status"].as_str() {
                                Some("connected") => phrase!("Connected", "Подключено"),
                                Some("disabled") => phrase!("Disabled", "Отключено"),
                                Some("needs_auth") => phrase!("Sign in required", "Требуется вход"),
                                Some("needs_client_registration") => phrase!("Registration required", "Требуется регистрация"),
                                Some("failed") => phrase!("Connection failed", "Ошибка подключения"),
                                _ => phrase!("Unknown", "Неизвестно"),
                            };
                            (k.clone(), label.into())
                        })
                        .collect(),
                );
            }
        }
    }
}
