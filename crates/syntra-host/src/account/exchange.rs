use super::install::sha256;
use super::store::{Paid, Secret};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::Read;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

const ORIGIN: &str = "https://api.z.ai";
const KEY_NAME: &str = "zcode-api-key";
const LIMIT: u64 = 256 << 10;
const EARLY: Duration = Duration::from_secs(180);
const ENTITLEMENT: Duration = Duration::from_secs(1800);

#[derive(Clone)]
pub(super) struct Access {
    pub token: Secret,
    pub key: String,
    until: Instant,
}

#[derive(Default)]
struct Known {
    access: Option<Access>,
    entitled: Option<(bool, Instant)>,
}

pub(super) struct Exchange {
    origin: String,
    version: String,
    client: ureq::Agent,
}

static KNOWN: LazyLock<Mutex<HashMap<String, Known>>> = LazyLock::new(Mutex::default);

pub(super) fn scope(paid: &Paid) -> String {
    sha256(&json!(["zai", paid.identity, paid.login.expose()]).to_string())
}

fn id(value: &Value) -> Option<&str> {
    value.as_str().map(str::trim).filter(|id| !id.is_empty() && id.len() <= 512 && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')))
}

fn data(mut reply: Value) -> Option<Value> {
    let code = &reply["code"];
    let good = code.is_null() || [0, 200].iter().any(|ok| code == ok || code.as_str() == Some(ok.to_string().as_str()));
    (good && reply["success"] != false).then(|| reply["data"].take())
}

fn project(account: &Value) -> Option<(String, String)> {
    let organizations = account["organizations"].as_array()?;
    let named = |value: &Value, field: &str, name: &str| value[field].as_str().is_some_and(|text| text.contains(name));
    let organization = organizations.iter().find(|entry| named(entry, "organizationName", "默认机构")).or_else(|| organizations.first())?;
    let projects = organization["projects"].as_array()?;
    let project = projects.iter().find(|entry| named(entry, "projectName", "默认项目")).or_else(|| projects.first())?;
    Some((id(&organization["organizationId"])?.to_owned(), id(&project["projectId"])?.to_owned()))
}

fn active(subscription: &Value) -> bool {
    let coding = ["productId", "productName"].iter().any(|field| subscription[field].as_str().is_some_and(|text| text.to_ascii_lowercase().contains("coding")));
    coding && subscription["status"] == "VALID" && subscription["inCurrentPeriod"] == true
}

impl Exchange {
    pub fn new(version: &str) -> Self {
        Self::at(ORIGIN, version, true)
    }

    pub(super) fn at(origin: &str, version: &str, secure: bool) -> Self {
        #[expect(deprecated, reason = "Share the workspace ring TLS backend")]
        let tls = ureq::tls::TlsConfig::builder().unversioned_rustls_crypto_provider(rustls::crypto::ring::default_provider().into()).build();
        let client =
            ureq::Agent::config_builder().tls_config(tls).user_agent(concat!("Syntra/", env!("CARGO_PKG_VERSION"))).https_only(secure).max_redirects(0).timeout_global(Some(Duration::from_secs(15))).timeout_connect(Some(Duration::from_secs(5))).build().new_agent();
        Self { origin: origin.into(), version: version.into(), client }
    }

    fn call(&self, path: &str, authorization: &str, body: Option<Value>) -> Option<Value> {
        let url = format!("{}{path}", self.origin);
        let result = match body {
            Some(body) => self.client.post(&url).header("Authorization", authorization).header("Content-Type", "application/json").send(body.to_string()),
            None => self.client.get(&url).header("Authorization", authorization).call(),
        };
        let mut response = result.ok().filter(|response| response.status() == 200)?;
        data(serde_json::from_reader(response.body_mut().as_reader().take(LIMIT)).ok()?)
    }

    fn request(&self, paid: &Paid) -> Option<Access> {
        let login = paid.login.expose();
        let bearer = format!("Bearer {login}");
        let (organization, project) = project(&self.call("/api/biz/customer/getCustomerInfo", login, None)?)?;
        let keys = format!("/api/biz/v1/organization/{organization}/projects/{project}/api_keys");
        let listed = self.call(&keys, &bearer, None)?;
        let key = match listed.as_array()?.iter().find(|entry| entry["name"] == KEY_NAME) {
            Some(entry) => id(&entry["apiKey"])?.to_owned(),
            None => id(&self.call(&keys, &bearer, Some(json!({"name":KEY_NAME,"usageScene":1})))?["apiKey"])?.to_owned(),
        };
        let asked = Instant::now();
        let issued = self.call(&format!("{keys}/{key}/access_tokens"), &bearer, Some(json!({"clientType":"zcode","clientVersion":self.version})))?;
        let lifetime = Duration::from_secs(issued["expiresIn"].as_u64().filter(|seconds| (1..=31_536_000).contains(seconds))?);
        if issued["enable"] == false {
            return None;
        }
        Some(Access { token: Secret::new(issued["accessToken"].as_str()?)?, key, until: asked + lifetime.saturating_sub(EARLY) })
    }

    pub fn access(&self, paid: &Paid, rejected: Option<&str>) -> Option<Access> {
        let scope = scope(paid);
        let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
        if known.len() > 16 {
            known.clear();
        }
        let entry = known.entry(scope).or_default();
        let usable = |access: &&Access| access.until > Instant::now() && rejected.is_none_or(|fingerprint| fingerprint != sha256(access.token.expose()));
        if let Some(access) = entry.access.as_ref().filter(usable) {
            return Some(access.clone());
        }
        entry.access = self.request(paid);
        entry.access.clone()
    }

    pub fn entitled(&self, paid: &Paid) -> bool {
        let scope = scope(paid);
        let known = || KNOWN.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((entitled, _)) = known().get(&scope).and_then(|entry| entry.entitled).filter(|(_, at)| at.elapsed() < ENTITLEMENT) {
            return entitled;
        }
        let Some(access) = self.access(paid, None) else { return false };
        let Some(listed) = self.call("/api/biz/subscription/list", access.token.expose(), None) else { return false };
        let Some(entitled) = listed.as_array().map(|entries| entries.iter().any(active)) else { return false };
        known().entry(scope).or_default().entitled = Some((entitled, Instant::now()));
        entitled
    }
}
