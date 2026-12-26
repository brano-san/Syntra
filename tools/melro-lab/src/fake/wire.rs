use serde::{
    Serialize, Serializer,
    ser::{SerializeMap, SerializeSeq},
};
use serde_json::Value;
use std::{
    io::{self, Write},
    sync::LazyLock,
};

static ORDERS: LazyLock<Vec<Vec<&str>>> = LazyLock::new(|| include_str!("fields.txt").lines().filter(|line| !line.is_empty()).map(|line| line.split_ascii_whitespace().collect()).collect());
struct Ordered<'a>(&'a Value);

impl Serialize for Ordered<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            Value::Object(object) => {
                let mut map = serializer.serialize_map(Some(object.len()))?;
                let variant: Option<&[&str]> = match self.0["type"].as_str() {
                    Some("tool_result") if self.0["is_error"] == true => Some(&["type", "content", "is_error", "tool_use_id"]),
                    Some("message_delta") if self.0["delta"]["stop_reason"].is_null() => Some(&["type", "context_management", "delta", "usage"]),
                    _ => None,
                };
                let mut candidates = variant.into_iter().chain(ORDERS.iter().map(Vec::as_slice));
                if let Some(keys) = candidates.find(|keys| keys.len() == object.len() && keys.iter().all(|&key| object.contains_key(key))) {
                    for &key in keys {
                        map.serialize_entry(key, &Ordered(&object[key]))?;
                    }
                } else {
                    for (key, value) in object {
                        map.serialize_entry(key, &Ordered(value))?;
                    }
                }
                map.end()
            }
            Value::Array(values) => {
                let mut seq = serializer.serialize_seq(Some(values.len()))?;
                for value in values {
                    seq.serialize_element(&Ordered(value))?;
                }
                seq.end()
            }
            scalar => scalar.serialize(serializer),
        }
    }
}

pub fn send(v: Value) -> io::Result<()> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    serde_json::to_writer(&mut out, &Ordered(&v))?;
    writeln!(out)?;
    out.flush()
}

pub fn encoded(v: &Value) -> serde_json::Result<String> {
    serde_json::to_string(&Ordered(v))
}

pub fn long_line(v: Value, mib: usize) -> io::Result<()> {
    let frame = encoded(&v)?;
    let (before, after) = frame.split_once(&format!("\"text\":\"{MARKER}\"")).ok_or_else(|| io::Error::other("missing payload"))?;
    let mut out = io::stdout().lock();
    out.write_all(before.as_bytes())?;
    out.write_all(b"\"text\":\"")?;
    let chunk = [b'x'; 16384];
    for _ in 0..mib * 64 {
        out.write_all(&chunk)?;
    }
    writeln!(out, "\"{after}")?;
    out.flush()
}

pub const MARKER: &str = "__lab_large_payload__";
