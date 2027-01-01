use super::exchange::{self, Exchange};
use super::install::Install;
use super::store::Store;
use super::*;
use crossbeam_channel::{Sender, bounded};
use serde_json::{Value, json};
use std::io::{self, Read};
use std::sync::Arc;
use std::time::Duration;

const CONFIGURE: &str = "syntra-account";
const HEADERS: &str = "interaction/requestProviderRuntimeHeaders";
const CANCELLED: &str = "interaction/providerRuntimeHeadersCancelled";
const FREE: &str = "account:zai-start-plan";
const PAID: &str = "account:zai-individual-coding-plan";
const ENTITLEMENT_WAIT: Duration = Duration::from_secs(6);
const LONGEST: usize = 64 << 10;

const SIGN_IN: &str = "ZCode account unavailable. Please sign in to ZCode again.";
const VERIFICATION: &str = "ZCode security verification is required.";

pub(crate) struct Bridge {
    store: Store,
    exchange: Exchange,
    revision: String,
    plans: Vec<&'static str>,
}

fn personal_config(launch: &Launch) -> Option<String> {
    let inherited = |name: &str| match launch.env.iter().rev().find(|(key, _)| key == name) {
        Some((_, value)) => value.clone(),
        None => std::env::var(name).ok(),
    };
    let filled = |value: &String| !value.trim().is_empty();
    inherited("ZCODE_PERSONAL_PROVIDER_CONFIG_FILE").filter(filled).or_else(|| {
        let base = inherited("ZCODE_DATA_BASE_DIR").filter(filled).unwrap_or_else(|| resolve::facts().home);
        Path::new(&base).join(".zcode").join("v2").join("provider_config.json").into_os_string().into_string().ok()
    })
}

fn line(value: &Value) -> Vec<u8> {
    let mut bytes = value.to_string().into_bytes();
    bytes.push(b'\n');
    bytes
}

fn refused(id: &Value, reason: &str) -> Vec<u8> {
    line(&json!({"id":id,"result":{"headersApplied":false,"errorMessage":reason}}))
}

enum Found {
    Configured,
    Cancelled,
    Headers(Value),
}

fn recognize(bytes: &[u8]) -> Option<Found> {
    let has = |text: &str| memchr::memmem::find(bytes, text.as_bytes()).is_some();
    if !has(CONFIGURE) && !has("untimeHeaders") {
        return None;
    }
    let mut frame: Value = serde_json::from_slice(bytes).ok()?;
    match frame["method"].as_str() {
        None if frame["id"] == CONFIGURE => Some(Found::Configured),
        Some(HEADERS) if !frame["id"].is_null() => Some(Found::Headers(frame.take())),
        Some(CANCELLED) => Some(Found::Cancelled),
        _ => None,
    }
}

impl Bridge {
    pub fn open(launch: &mut Launch) -> Option<Self> {
        if !launch.zcode() || !launch.args.iter().any(|arg| arg == "app-server") {
            return None;
        }
        let store = Store::new(folder(launch, Path::new(&resolve::facts().home)));
        let (free, paid) = (store.free(), store.paid());
        if free.is_none() && paid.is_none() {
            return None;
        }
        let install = Install::of(launch)?;
        let personal = personal_config(launch)?;
        let mut plans = Vec::new();
        if free.is_some() {
            plans.push(FREE);
        }
        if let Some(paid) = paid {
            let (sender, receiver) = bounded(1);
            let exchange = Exchange::new(&install.version);
            let started = std::thread::Builder::new().name("zcode-plan".into()).spawn(move || {
                let _ = sender.send(exchange.entitled(&paid));
            });
            if started.is_ok() && receiver.recv_timeout(ENTITLEMENT_WAIT) == Ok(true) {
                plans.push(PAID);
            }
        }
        launch.env.extend([("ZCODE_BUILTIN_PROVIDER_CONFIG_FILE".into(), Some(install.builtin)), ("ZCODE_PERSONAL_PROVIDER_CONFIG_FILE".into(), Some(personal)), ("ZCODE_APP_VERSION".into(), Some(install.version.clone()))]);
        Some(Self { store, exchange: Exchange::new(&install.version), revision: install.revision, plans })
    }

    #[cfg(test)]
    pub(super) fn with(dir: PathBuf, exchange: Exchange, plans: Vec<&'static str>) -> Self {
        Self { store: Store::new(dir), exchange, revision: "revision".into(), plans }
    }

    pub fn greeting(&self) -> Vec<u8> {
        let mut providers = serde_json::Map::new();
        let mut states = serde_json::Map::new();
        for plan in &self.plans {
            providers.insert((*plan).into(), json!({"access":{"type":"zhipu-account","entitled":true}}));
            states.insert((*plan).into(), json!({"availability":"available","entitled":true,"current":true}));
        }
        line(&json!({"id":CONFIGURE,"method":"provider/updateAccountConfig","params":{"revision":CONFIGURE,"basedOnZCodeBuiltinRevision":self.revision,"providers":providers,"states":states}}))
    }

    fn answer(&self, frame: &Value) -> Vec<u8> {
        let (id, params) = (&frame["id"], &frame["params"]);
        if params["reason"] == "captcha-retry" {
            return refused(id, VERIFICATION);
        }
        let auth = match params["providerId"].as_str() {
            Some(FREE) => self.store.free().map(|token| json!({"apiKey":token.expose()})),
            Some(PAID) => self.store.paid().and_then(|paid| {
                let scope = exchange::scope(&paid);
                if params["expectedAccountScope"].as_str().is_some_and(|expected| expected != scope) {
                    return None;
                }
                let access = self.exchange.access(&paid, params["rejectedProjectTokenFingerprint"].as_str())?;
                Some(json!({"apiKey":access.token.expose(),"apiKeyId":access.key,"accountScope":scope}))
            }),
            _ => None,
        };
        auth.map_or_else(|| refused(id, SIGN_IN), |auth| line(&json!({"id":id,"result":{"headersApplied":true,"requestAuth":auth}})))
    }
}

pub(crate) struct Filter<R> {
    stream: R,
    bridge: Arc<Bridge>,
    configured: Option<Sender<()>>,
    reply: Arc<dyn Fn(Vec<u8>) + Send + Sync>,
    pending: Vec<u8>,
    ready: Vec<u8>,
    sent: usize,
    long: bool,
}

impl<R: Read> Filter<R> {
    pub fn new(stream: R, bridge: Arc<Bridge>, configured: Sender<()>, reply: Arc<dyn Fn(Vec<u8>) + Send + Sync>) -> Self {
        Self { stream, bridge, configured: Some(configured), reply, pending: Vec::new(), ready: Vec::new(), sent: 0, long: false }
    }

    fn handle(&mut self, found: Found) {
        match found {
            Found::Configured => self.configured = None,
            Found::Cancelled => {}
            Found::Headers(frame) => {
                let (bridge, reply) = (self.bridge.clone(), self.reply.clone());
                let id = frame["id"].clone();
                let started = std::thread::Builder::new().name("zcode-account".into()).spawn(move || reply(bridge.answer(&frame)));
                if started.is_err() {
                    (self.reply)(refused(&id, SIGN_IN));
                }
            }
        }
    }

    fn accept(&mut self, mut bytes: &[u8]) {
        while let Some(end) = memchr::memchr(b'\n', bytes) {
            let (part, rest) = bytes.split_at(end + 1);
            bytes = rest;
            self.pending.extend_from_slice(part);
            let found = if std::mem::take(&mut self.long) { None } else { recognize(&self.pending) };
            match found {
                Some(found) => {
                    self.pending.clear();
                    self.handle(found);
                }
                None => self.ready.append(&mut self.pending),
            }
        }
        self.pending.extend_from_slice(bytes);
        if self.long || self.pending.len() > LONGEST {
            self.long = true;
            self.ready.append(&mut self.pending);
        }
    }
}

impl<R: Read> Read for Filter<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while self.sent == self.ready.len() {
            self.ready.clear();
            self.sent = 0;
            let size = self.stream.read(out)?;
            if size == 0 {
                self.configured = None;
                self.ready.append(&mut self.pending);
                if self.ready.is_empty() {
                    return Ok(0);
                }
                break;
            }
            self.accept(&out[..size]);
        }
        let size = (self.ready.len() - self.sent).min(out.len());
        out[..size].copy_from_slice(&self.ready[self.sent..self.sent + size]);
        self.sent += size;
        Ok(size)
    }
}
