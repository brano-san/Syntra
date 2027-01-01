use super::*;
use std::io::{BufWriter, Write};
use serde_json::{json, Value};

pub(super) struct Output {
    file: BufWriter<std::fs::File>,
    path: PathBuf,
    dataset: Dataset,
    csv: bool,
    header: bool,
    done: bool,
    metadata: String,
}
impl Drop for Output {
    fn drop(&mut self) {
        if !self.done {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}
fn csv_value(text: &str) -> String {
    let escape = if text.trim_start().starts_with(['=', '+', '-', '@']) || text.starts_with(['\r', '\t', '\n']) { "'" } else { "" };
    format!("\"{escape}{}\"", text.replace('"', "\"\""))
}
fn flatten(prefix: &str, v: &Value, fields: &mut BTreeMap<String, String>) {
    if let Some(obj) = v.as_object() {
        for (k, v) in obj {
            flatten(&format!("{prefix}{k}."), v, fields)
        }
    } else {
        fields.insert(
            prefix.trim_end_matches('.').into(),
            match v {
                Value::Null => String::new(),
                Value::String(s) => s.clone(),
                _ => v.to_string(),
            },
        );
    }
}
impl Output {
    pub fn open(task: &Task, q: &Query, r: &Report, window: &dates::Window) -> Result<Option<Self>> {
        let Task::Export(path, dataset) = task else { return Ok(None) };
        let ext = path.extension().and_then(|s| s.to_str()).unwrap_or_default();
        let csv = ext.eq_ignore_ascii_case("csv");
        if !csv && !ext.eq_ignore_ascii_case("json") {
            return Err(Error::InvalidData);
        }
        let metadata=json!({"from_ms":window.start,"to_ms_exclusive":window.end,"start":r.from,"end":r.to,"timezone":r.zone,"filters":q.filters,"text_filter_active":!q.search.is_empty(),"split_models":q.split_models,"dataset":dataset,"duration_unit":"ms","usage_unit":"tokens","missing":"null or empty","partial_index":r.indexing}).to_string();
        let file = std::fs::OpenOptions::new().write(true).create_new(true).open(path)?;
        let mut out = Self { file: BufWriter::new(file), path: path.clone(), dataset: *dataset, csv, header: false, done: false, metadata };
        if csv {
            out.file.write_all(&[0xef, 0xbb, 0xbf])?;
        } else {
            write!(out.file, "{{\"metadata\":{},\"rows\":[", out.metadata)?;
        }
        Ok(Some(out))
    }
    fn row(&mut self, value: Value) -> Result<()> {
        if self.csv {
            let mut fields = BTreeMap::new();
            flatten("", &value, &mut fields);
            if !self.header {
                write!(self.file, "metadata,{}\r\n", fields.keys().cloned().collect::<Vec<_>>().join(","))?;
            }
            write!(self.file, "{},{}\r\n", csv_value(&self.metadata), fields.values().map(|v| csv_value(v)).collect::<Vec<_>>().join(","))?;
        } else {
            if self.header {
                self.file.write_all(b",")?;
            }
            serde_json::to_writer(&mut self.file, &value)?;
        }
        self.header = true;
        Ok(())
    }
    pub fn entry(&mut self, e: &Entry) -> Result<()> {
        if self.dataset == Dataset::Turns {
            let mut value = serde_json::to_value(e)?;
            value["duration_ms"] = json!(aggregate::elapsed(e));
            value["tokens"] = json!(e.summary.usage.and_then(|u| u.token_count()));
            value["cache_hit_percent"] = json!(e.summary.usage.and_then(|u| u.hit_rate()));
            let s = &mut value["summary"];
            if s["usage"].is_null() {
                s["usage"] = serde_json::to_value(syntra_core::event::TurnUsage::default())?;
                s["usage"]["partial"] = Value::Null;
            }
            if !e.activity_known {
                for key in ["commands", "succeeded", "failed", "added", "removed", "started_ms", "ended_ms"] {
                    s[key] = Value::Null;
                }
            }
            self.row(value)?;
        }
        Ok(())
    }
    pub fn finish(mut self, r: &Report) -> Result<()> {
        match self.dataset {
            Dataset::Turns => {}
            Dataset::Summary => self.row(json!({"totals":r.total,"wall_active_ms":r.wall_ms,"conversations":r.sessions}))?,
            d => {
                for (id, g) in if d == Dataset::Projects { &r.projects } else { &r.models } {
                    self.row(json!({"id":id,"data":g}))?;
                }
            }
        }
        if self.csv && !self.header {
            write!(self.file, "metadata,rows\r\n{},0\r\n", csv_value(&self.metadata))?;
        }
        if !self.csv {
            writeln!(self.file, "],\"unreadable_turns\":{}}}", r.unreadable)?;
        }
        self.file.flush()?;
        self.done = true;
        Ok(())
    }
}
