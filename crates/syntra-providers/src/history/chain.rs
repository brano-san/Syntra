use super::*;
use std::collections::HashMap;

const MAX_LINKS: usize = 65536;

struct Node {
    parent: Option<usize>,
    message: Option<String>,
    summary: bool,
    start: usize,
    count: u32,
}

#[derive(Default)]
pub(super) struct Chain {
    ids: HashMap<String, usize>,
    links: HashMap<String, Option<usize>>,
    nodes: Vec<Node>,
}

impl Chain {
    pub(super) fn track(&mut self, v: &Value, kind: &str, start: usize, count: u32, warnings: &mut u32) -> Result<(), Issue> {
        let message = matches!(kind, "user" | "assistant") && v["isMeta"] != true;
        let id = field(v, "uuid");
        if !message && id.is_none() || id.is_some_and(|s| self.ids.contains_key(s) || self.links.contains_key(s)) {
            return Ok(());
        }
        let previous = self.nodes.len().checked_sub(1);
        let boundary = v["subtype"] == "compact_boundary" || v["isCompactSummary"] == true;
        let new_root = message && kind == "user" && !boundary && v.get("parentUuid") == Some(&Value::Null) && !v["message"]["content"].as_array().is_some_and(|parts| parts.iter().any(|part| part["type"] == "tool_result"));
        let logical = field(v, "logicalParentUuid").filter(|_| boundary || v["parentUuid"].is_null());
        let parent = if new_root {
            None
        } else if let Some(key) = logical.or_else(|| field(v, "parentUuid")) {
            self.ids.get(key).copied().map(Some).or_else(|| self.links.get(key).copied()).unwrap_or_else(|| {
                *warnings += 1;
                previous
            })
        } else {
            if previous.is_some() && message && !boundary && v.get("parentUuid").is_some() {
                *warnings += 1;
            }
            previous
        };
        if !message {
            if let Some(id) = id.filter(|s| s.len() <= 256) {
                if self.links.len() >= MAX_LINKS {
                    self.links.clear();
                }
                self.links.insert(id.into(), parent);
            }
            return Ok(());
        }
        if self.nodes.len() >= MAX_RECORDS || id.is_some_and(|s| s.len() > 256) {
            return Err(Issue::Limit);
        }
        if let Some(id) = id {
            self.ids.insert(id.into(), self.nodes.len());
        }
        let message = field(&v["message"], "id").filter(|_| kind == "assistant");
        if message.is_some_and(|id| id.len() > 256) {
            return Err(Issue::Limit);
        }
        self.nodes.push(Node { parent, message: message.map(str::to_owned), summary: v["isCompactSummary"] == true, start, count });
        Ok(())
    }
}

impl Parser {
    pub(super) fn select_chain(&mut self) {
        let nodes = &self.chain.nodes;
        let mut next = nodes.len().checked_sub(1);
        let mut selected = vec![false; nodes.len()];
        let mut answers = HashSet::new();
        while let Some(index) = next {
            let node = &nodes[index];
            selected[index] = true;
            if let Some(id) = &node.message {
                answers.insert(id);
            }
            next = node.parent;
        }
        let mut keep = vec![false; self.records.len()];
        let mut calls = HashSet::new();
        let mut count = 0;
        let mut title = None;
        for (index, node) in nodes.iter().enumerate() {
            if !selected[index] && !node.message.as_ref().is_some_and(|id| answers.contains(id)) {
                continue;
            }
            let (end, after) = nodes.get(index + 1).map_or((self.records.len(), self.preview.count.unwrap_or_default()), |n| (n.start, n.count));
            keep[node.start..end].fill(true);
            count += after - node.count;
            for (_, record) in &self.records[node.start..end] {
                match record {
                    Record::Tool { key, .. } => {
                        calls.insert(key.clone());
                    }
                    Record::User { text, .. } if !node.summary && title.is_none() => title = redaction::title(text),
                    _ => {}
                }
            }
        }
        let mut keep = keep.into_iter();
        self.records.retain(|(_, record)| {
            keep.next().unwrap_or_default()
                || match record {
                    Record::Result { key, .. } | Record::Image { operation: Some(key), .. } => calls.contains(key),
                    _ => false,
                }
        });
        self.preview.count = Some(count);
        if !self.explicit_title {
            self.preview.title = title.unwrap_or_default();
        }
    }
}
