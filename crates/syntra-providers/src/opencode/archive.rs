use super::*;
use std::sync::Arc;
use syntra_core::history::{Archive, Listing, Preview, Record, Lineage};
use syntra_core::records::HistorySource;
use syntra_core::target::TargetPath;

pub enum History {
    Listing(Listing),
    Loaded(Box<Archive>),
}
pub struct Query {
    request: u64,
    home: TargetPath,
    profile: u64,
    entry: Option<Arc<Preview>>,
    stage: Stage,
    listing: Listing,
    cursor: Option<i64>,
    pages: u8,
}

enum Stage {
    Start,
    Messages,
    Verify(Box<Archive>),
}

impl Query {
    pub fn new(request: u64, home: TargetPath, profile: u64, entry: Option<Arc<Preview>>) -> Self {
        Self { request, home, profile, entry, stage: Stage::Start, listing: Listing::default(), cursor: None, pages: 0 }
    }
    pub(super) fn start(self, client: &mut Client, out: &mut Outbox) {
        let (cwd, path) = if let Some(row) = &self.entry {
            if row.provider != PROVIDER || row.file.target != self.home.target || row.source.profile != self.profile || !session::valid(row.source.session.as_str(), "ses_") {
                out.opencode_history = Some((self.request, None));
                return;
            }
            (row.source.directory.clone(), format!("/session/{}", row.source.session.as_str()))
        } else {
            (String::new(), "/experimental/session?limit=200".into())
        };
        Channel { client, session: None, cwd, out }.get(Request::History(Box::new(self)), &path);
    }
    fn preview(&self, v: &Value) -> Option<Preview> {
        if !v["workspaceID"].is_null() {
            return None;
        }
        let id = v["id"].as_str().filter(|s| session::valid(s, "ses_"))?;
        let directory = v["directory"].as_str().filter(|s| !s.is_empty() && s.len() < 4096 && !s.contains(char::is_control))?;
        let title = v["title"].as_str().filter(|s| catalog::clean(s)).unwrap_or(id);
        let parent = v["parentID"].as_str().filter(|s| session::valid(s, "ses_")).map(Into::into);
        Some(Preview {
            lineage: Lineage { parent, ..Default::default() },
            provider: PROVIDER,
            file: TargetPath { target: self.home.target.clone(), path: directory.into() },
            source: HistorySource { session: id.into(), directory: directory.into(), profile: self.profile, agent: None },
            title: title.into(),
            date: None,
            at_ms: v["time"]["created"].as_i64()?,
            last_activity_ms: v["time"]["updated"].as_i64()?,
            model: None,
            count: None,
            size: 0,
            damaged: false,
        })
    }

    pub(super) fn complete(mut self, status: u16, body: Value, w: &mut Channel<'_>) {
        let request = self.request;
        let failure = |out: &mut Outbox| out.opencode_history = Some((request, None));
        if status != 200 {
            return failure(w.out);
        }
        let Some(row) = &self.entry else {
            let paged = body["complete"] == true;
            let Some(items) = body.as_array().or_else(|| body["rows"].as_array()) else { return failure(w.out) };
            let mut list = std::mem::take(&mut self.listing);
            let mut seen = list.rows.iter().map(|r| r.source.session.clone()).collect::<std::collections::HashSet<_>>();
            let before = seen.len();
            self.pages += 1;
            for item in items.iter().take(if paged { 4000 } else { 200 }) {
                if let Some(row) = self.preview(item) {
                    if seen.insert(row.source.session.clone()) {
                        list.rows.push(Arc::new(row))
                    }
                } else {
                    list.unreadable += 1
                }
            }
            if !paged && items.len() >= 200 {
                let cursor = items.get(199).and_then(|v| v["time"]["updated"].as_i64());
                if let Some(next) = cursor.filter(|c| *c > 0 && self.cursor.is_none_or(|old| *c < old) && self.pages < 20 && seen.len() > before) {
                    self.cursor = Some(next);
                    self.listing = list;
                    w.cwd.clear();
                    w.get(Request::History(Box::new(self)), &format!("/experimental/session?limit=200&cursor={next}"));
                    return;
                }
                list.truncated = true;
            }
            list.rows.sort_by_key(|r| std::cmp::Reverse(r.last_activity_ms));
            w.out.opencode_history = Some((request, Some(History::Listing(list))));
            return;
        };
        w.cwd = row.source.directory.clone();
        let base = format!("/session/{}", row.source.session.as_str());
        if !matches!(self.stage, Stage::Messages)
            && !self.preview(&body).is_some_and(|p| p.title == row.title && p.lineage.parent == row.lineage.parent && p.source == row.source && p.provider == row.provider && p.file == row.file && p.at_ms == row.at_ms && p.last_activity_ms == row.last_activity_ms)
        {
            return failure(w.out);
        }
        match self.stage {
            Stage::Start => {
                self.stage = Stage::Messages;
                w.get(Request::History(Box::new(self)), &format!("{base}/message"));
            }
            Stage::Messages => {
                let Some(archive) = archive(row, &body) else { return failure(w.out) };
                self.stage = Stage::Verify(Box::new(archive));
                w.get(Request::History(Box::new(self)), &base);
            }
            Stage::Verify(data) => w.out.opencode_history = Some((request, Some(History::Loaded(data)))),
        }
    }
}

fn archive(row: &Preview, body: &Value) -> Option<Archive> {
    let mut records = vec![];
    let mut warnings = 0;
    let mut preview = row.clone();
    let mut seen = std::collections::HashSet::new();
    for message in body.as_array()? {
        let info = &message["info"];
        let id = info["id"].as_str().filter(|id| session::valid(id, "msg_"))?;
        let time = info["time"]["created"].as_i64()?;
        if info["sessionID"] != row.source.session.as_str() || !seen.insert(id) {
            return None;
        }
        let user = info["role"] == "user";
        if !user && info["role"] != "assistant" {
            return None;
        }
        if let (Some(provider), Some(model)) = (info["providerID"].as_str(), info["modelID"].as_str()) {
            if catalog::clean(provider) && catalog::clean(model) {
                preview.model = Some(format!("{provider}/{model}"))
            }
        }
        let mut text = String::new();
        let mut attachments = vec![];
        for part in message["parts"].as_array()? {
            if part["sessionID"] != row.source.session.as_str() || part["messageID"] != id {
                return None;
            }
            if part["synthetic"] == true || part["ignored"] == true {
                continue;
            }
            let key: NativeId = part["id"].as_str()?.into();
            match part["type"].as_str() {
                Some("text") => {
                    let value = part["text"].as_str()?;
                    if credential_marker(value) || value.contains(['\u{1e}', '\u{1f}']) {
                        warnings += 1;
                        continue;
                    }
                    if user {
                        text.push_str(value)
                    } else {
                        records.push((time, Record::Assistant { key, text: value.into() }))
                    }
                }
                Some("file") if user => {
                    if let Some(path) = attachment_path(part, row.file.target.path_style()) {
                        let mime = part["mime"].as_str().unwrap_or("text/plain");
                        attachments.push(Attachment { source: TargetPath { target: row.file.target.clone(), path: path.into() }, media_type: mime.into(), image: mime.starts_with("image/") });
                    } else {
                        warnings += 1;
                        if !text.is_empty() {
                            text.push('\n');
                        }
                        text.push_str(phrase!("[Attachment unavailable]", "[Вложение недоступно]"));
                    }
                }
                Some("tool") if !user => {
                    let operation = feed::tools::operation(part, Some(row.source.directory.clone()));
                    records.push((time, Record::Tool { key: key.clone(), operation }));
                    if matches!(part["state"]["status"].as_str(), Some("completed" | "error")) {
                        let result = feed::tools::result(&part["state"], false);
                        records.push((time, Record::Result { key, result }))
                    }
                }
                _ => {}
            }
            if records.len() > 32768 {
                return None;
            }
        }
        if user && (!text.is_empty() || !attachments.is_empty()) {
            records.push((time, Record::User { key: id.into(), text: text.into(), attachments }))
        }
    }
    if records.is_empty() {
        return None;
    }
    Some(Archive { preview, records, warnings, agents: vec![] })
}

fn attachment_path(part: &Value, style: PathStyle) -> Option<String> {
    let mut path = if let Some(source) = part["source"]["path"].as_str() {
        source.to_owned()
    } else {
        let url = part["url"].as_str()?.strip_prefix("file://")?;
        if !url.starts_with('/') || url.starts_with("//") || url.contains(['?', '#']) {
            return None;
        }
        let mut bytes = Vec::new();
        let mut it = url.bytes();
        while let Some(b) = it.next() {
            if b == b'%' {
                let high = char::from(it.next()?).to_digit(16)?;
                let low = char::from(it.next()?).to_digit(16)?;
                bytes.push((high * 16 + low) as u8);
            } else {
                bytes.push(b)
            }
        }
        let decoded = String::from_utf8(bytes).ok()?;
        if style == PathStyle::Windows {
            decoded.strip_prefix('/')?.to_owned()
        } else {
            decoded
        }
    };
    if path.len() > 4096 || path.contains(char::is_control) || path.split(['\\', '/']).any(|s| s == "..") {
        return None;
    }
    match style {
        PathStyle::Windows => {
            if !matches!(path.as_bytes(),[d,b':',b'/'|b'\\',..] if d.is_ascii_alphabetic()) || path[2..].contains(':') {
                return None;
            }
            path = path.replace('/', "\\");
        }
        PathStyle::Posix if !path.starts_with('/') || path.starts_with("//") => return None,
        _ => {}
    }
    Some(path)
}
