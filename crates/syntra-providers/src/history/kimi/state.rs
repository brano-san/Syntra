use super::*;

pub const STATE_LIMIT: u64 = 1 << 20;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub folder: String,
    pub remote: bool,
    pub title: Option<String>,
    pub archived: bool,
    pub client: Option<String>,
    pub forked_from: Option<String>,
    pub parent: Option<String>,
    pub created_ms: Option<i64>,
}

impl State {
    pub const LIMIT: u64 = STATE_LIMIT;

    pub fn parse(bytes: &[u8], session: &str) -> Option<Self> {
        let v: Value = serde_json::from_slice(bytes).ok()?;
        if field(&v, "id").is_some_and(|id| id != session) || !v.is_object() {
            return None;
        }
        let custom = &v["custom"];
        let folder = field(&v, "cwd").or_else(|| field(&v, "workDir")).or_else(|| field(custom, "cwd")).filter(|s| !crate::acp::credentials(s)).map(|s| short(s, 1024)).unwrap_or_default();
        let related = |id: Option<&str>| id.filter(|id| session_id(id) && *id != session).map(str::to_owned);
        let mut hidden = 0;
        Some(Self {
            folder,
            remote: field(&v, "environmentId").is_some_and(|id| id != "local"),
            title: field(&v, "title").and_then(|title| redaction::title(&visible(title, &mut hidden))),
            archived: v["archived"] == true,
            client: owned(&v, "clientKind"),
            forked_from: related(field(&v, "forkedFrom")),
            parent: related(field(custom, "parent_session_id")),
            created_ms: millis(&v, "createdAt").or_else(|| field(&v, "createdAt").and_then(timestamp)),
        })
    }
}
