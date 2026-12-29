use super::*;
use std::collections::HashMap;

struct Node {
    parent: Option<usize>,
    start: usize,
    count: u32,
}

#[derive(Default)]
pub(super) struct Chain {
    ids: HashMap<String, usize>,
    nodes: Vec<Node>,
    leaf: Option<usize>,
    linked: bool,
}

impl Chain {
    pub(super) fn track(&mut self, v: &Value, kind: &str, start: usize, count: u32) -> Result<(), Issue> {
        let message = matches!(kind, "user" | "assistant") && v["isMeta"] != true;
        let id = field(v, "uuid");
        if !message && id.is_none() || id.is_some_and(|s| self.ids.contains_key(s)) {
            return Ok(());
        }
        if self.nodes.len() >= MAX_RECORDS || id.is_some_and(|s| s.len() > 256) {
            return Err(Issue::Limit);
        }
        let parent = match v.get("parentUuid") {
            Some(Value::String(parent)) => {
                self.linked = true;
                self.ids.get(parent).copied()
            }
            Some(Value::Null) => None,
            _ => self.leaf,
        };
        let index = self.nodes.len();
        if let Some(id) = id {
            self.ids.insert(id.into(), index);
        }
        if message {
            self.leaf = Some(index);
        }
        self.nodes.push(Node { parent, start, count });
        Ok(())
    }
}

impl Parser {
    pub(super) fn select_chain(&mut self) {
        if !self.chain.linked {
            return;
        }
        let mut next = self.chain.leaf;
        let mut keep = vec![false; self.records.len()];
        let mut count = 0;
        while let Some(index) = next {
            let node = &self.chain.nodes[index];
            let (end, after) = self.chain.nodes.get(index + 1).map_or((self.records.len(), self.preview.count.unwrap_or_default()), |n| (n.start, n.count));
            keep[node.start..end].fill(true);
            count += after - node.count;
            next = node.parent;
        }
        let mut keep = keep.into_iter();
        self.records.retain(|_| keep.next().unwrap_or_default());
        self.preview.count = Some(count);
        if !self.explicit_title {
            self.preview.title = self
                .records
                .iter()
                .find_map(|(_, record)| match record {
                    Record::User { text, .. } => redaction::title(text),
                    _ => None,
                })
                .unwrap_or_default();
        }
    }
}
