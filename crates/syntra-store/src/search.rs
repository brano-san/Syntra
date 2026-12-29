use crate::*;
use syntra_core::{
    event::{ApprovalSubject, Scope},
    transcript::{BlockId, Body},
};
use std::borrow::Cow;

pub fn plain(body: &Body) -> Cow<'_, str> {
    let mut fields = Vec::<&str>::new();
    match body {
        Body::Assistant { text, .. } => return Cow::Borrowed(text),
        Body::User { text, .. } => return Cow::Borrowed(text),
        Body::Image { alt, .. } => return Cow::Borrowed(alt),
        Body::Boundary { .. } => return Cow::Borrowed(""),
        Body::Notice { text, detail, .. } => {
            fields.push(text);
            fields.extend(detail.as_deref());
        }
        Body::Plan { steps, proposal, .. } => {
            fields.extend(steps.iter().map(|s| s.text.as_str()));
            fields.extend(proposal.as_deref());
        }
        Body::Approval { request, .. } => {
            fields.extend(request.reason.as_deref());
            match &request.subject {
                ApprovalSubject::Command { command, extra, .. } => {
                    fields.push(command);
                    fields.extend(extra.iter().map(String::as_str))
                }
                ApprovalSubject::Edit { changes } => {
                    for c in changes {
                        fields.push(&c.path);
                        fields.extend(c.diff.as_deref());
                    }
                }
                ApprovalSubject::Tool { name, input } => {
                    fields.push(name);
                    fields.push(input)
                }
                ApprovalSubject::Questions(q) => {
                    for item in q {
                        fields.push(&item.header);
                        fields.push(&item.text)
                    }
                }
            }
        }
        Body::Work(group) => {
            fields.extend(group.reasoning.iter().map(AsRef::as_ref));
            fields.extend(group.agents.iter().map(|a| a.name.as_str()));
            fields.extend(group.images.iter().map(|i| i.alt.as_str()));
            for item in &group.operations {
                fields.push(&item.operation.title);
                fields.extend(item.operation.input.as_deref());
                fields.extend(item.operation.paths.iter().map(String::as_str));
                fields.extend(item.result.error.as_deref());
                for c in &item.result.changes {
                    fields.push(&c.path);
                    fields.extend(c.diff.as_deref());
                }
            }
        }
    }
    Cow::Owned(fields.join("\n"))
}

fn terms(query: &str) -> Result<Vec<String>> {
    if query.len() > 4096 {
        return Err(Error::TooLarge);
    }
    let terms: Vec<_> = query.split(|c: char| !c.is_alphanumeric()).filter(|s| !s.is_empty()).map(|s| format!("\"{s}\"*")).collect();
    if terms.len() > 32 {
        return Err(Error::TooLarge);
    }
    Ok(terms)
}

fn matches(terms: &[String]) -> String {
    let parts = terms.iter().enumerate().map(|(i, _)| format!("SELECT coalesce(p.owner,h.rowid) owner,h.rowid hit,{i} term FROM history h LEFT JOIN parts p ON p.id=h.rowid WHERE history MATCH ?{}", i + 1)).collect::<Vec<_>>().join(" UNION ALL ");
    format!("WITH hits AS ({parts}), matched AS (SELECT owner,min(hit) hit FROM hits GROUP BY owner HAVING count(DISTINCT term)={}) ", terms.len())
}

fn excerpt(value: &str, query: &str) -> String {
    let lower = value.to_lowercase();
    let at = query.split(|c: char| !c.is_alphanumeric()).filter(|s| !s.is_empty()).filter_map(|s| lower.find(&s.to_lowercase())).min().unwrap_or_default();
    let start = value.floor_char_boundary(at.saturating_sub(80).min(value.len()));
    value[start..].chars().take(180).collect()
}
pub fn history(db: &Connection, query: &str, limit: u32) -> Result<Vec<HistoryHit>> {
    let terms = terms(query)?;
    if terms.is_empty() {
        return Ok(Vec::new());
    }
    let sql = matches(&terms)
        + &format!("SELECT s.id,b.stream,b.block,m.hit,s.provider FROM matched m LEFT JOIN blocks b ON b.id=m.owner JOIN sessions s ON s.id=coalesce(b.session,-m.owner) WHERE s.deleted_ms IS NULL ORDER BY s.active_ms DESC,s.id,b.block LIMIT {}", limit.min(1000));
    let mut stmt = db.prepare(&sql)?;
    let mut rows = stmt.query(rusqlite::params_from_iter(&terms))?;
    let mut hits = Vec::new();
    let mut context_budget = 8_u64 << 20;
    while let Some(row) = rows.next()? {
        let session = SessionId(row.get(0)?);
        let id: i64 = row.get(3)?;
        let (stream, block, excerpt) = if id < 0 {
            let title: String = db.query_row("SELECT title FROM sessions WHERE id=?", [session.0], |r| r.get(0))?;
            (Scope::Foreground, None, excerpt(&title, query))
        } else {
            let (owner, pos, kind, text, body, carry) = db
                .prepare_cached(
                    "SELECT p.owner,p.pos,b.kind,p.data,CASE WHEN p.data IS NULL OR b.kind=1 THEN b.body END,
                (SELECT carry FROM parts WHERE owner=p.owner AND (leaf=p.leaf OR (p.leaf=0 AND leaf=-1)) AND pos<p.pos ORDER BY pos DESC LIMIT 1)
                FROM parts p JOIN blocks b ON b.id=p.owner WHERE p.id=?",
                )?
                .query_row([id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, u64>(1)?, r.get::<_, usize>(2)?, r.get::<_, Option<String>>(3)?, r.get::<_, Option<Vec<u8>>>(4)?, r.get::<_, Option<String>>(5)?)))?;
            let codex = blocks::assistant(kind) && row.get::<_, String>(4)? == syntra_core::event::ProviderKind::Codex.label();
            let snippet = match text {
                Some(text)
                    if codex
                        && pos + text.len() as u64 + 4096 <= context_budget
                        && (text.contains(':') || carry.as_deref().is_some_and(|s| s.contains(':')) || !text[..text.floor_char_boundary(text.len().min(4096))].contains('\n') || text.lines().next().is_some_and(|l| l.contains('}'))) =>
                {
                    let end = pos + text.len() as u64 + 4096;
                    context_budget -= end;
                    let content = blocks::body(&body.ok_or(Error::InvalidData)?)?;
                    let mut full = plain(&content).into_owned();
                    full.push_str(&blocks::range(db, owner, Leaf::Text, full.len() as u64, end)?);
                    excerpt(&syntra_core::directives::readable(&full), query)
                }
                Some(text) => excerpt(&(carry.unwrap_or_default() + &text), query),
                None => {
                    let content = blocks::body(&body.ok_or(Error::InvalidData)?)?;
                    let plain = plain(&content);
                    if codex {
                        excerpt(&syntra_core::directives::readable(&plain), query)
                    } else {
                        excerpt(&plain, query)
                    }
                }
            };
            (decode(&row.get::<_, Vec<u8>>(1)?)?, Some(BlockId(row.get(2)?)), snippet)
        };
        hits.push(HistoryHit { session, stream, block, excerpt });
    }
    Ok(hits)
}
pub fn find(db: &Connection, s: SessionId, scope: &Scope, query: &str) -> Result<Vec<BlockId>> {
    revision(db, s)?;
    let terms = terms(query)?;
    if terms.is_empty() {
        return Ok(Vec::new());
    }
    let narrow = terms.iter().any(|term| term.trim_matches(['"', '*']).chars().count() <= 2);
    let bounds = if narrow { "limits AS (SELECT min(p.id) lo,max(p.id) hi FROM blocks b CROSS JOIN parts p ON p.owner=b.id WHERE b.session=?1 AND b.stream=?2)," } else { "" };
    let range = if narrow { "AND h.rowid BETWEEN (SELECT lo FROM limits) AND (SELECT hi FROM limits)" } else { "" };
    let parts = (3..terms.len() + 3)
        .map(|param| {
            format!(
                "SELECT b.block,{param} FROM history h CROSS JOIN parts p ON p.id=h.rowid CROSS JOIN blocks b ON b.id=p.owner
         WHERE history MATCH ?{param} {range} AND b.session=?1 AND b.stream=?2"
            )
        })
        .collect::<Vec<_>>()
        .join(" UNION ALL ");
    let sql = format!("WITH {bounds} hits(block,term) AS ({parts}) SELECT block FROM hits GROUP BY block HAVING count(DISTINCT term)={} ORDER BY block", terms.len());
    let mut stmt = db.prepare(&sql)?;
    stmt.raw_bind_parameter(1, s.0)?;
    stmt.raw_bind_parameter(2, encode(scope)?)?;
    for (i, t) in terms.iter().enumerate() {
        stmt.raw_bind_parameter(i + 3, t)?
    }
    let mut rows = stmt.raw_query();
    let mut ids = Vec::new();
    while let Some(r) = rows.next()? {
        ids.push(BlockId(r.get(0)?))
    }
    Ok(ids)
}
