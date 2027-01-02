#![allow(clippy::unwrap_used)]
use super::bridge::{Bridge, Filter};
use super::exchange::{Exchange, scope};
use super::install::{packaged_version, sha256};
use super::store::{Store, decrypt};
use super::*;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use crossbeam_channel::{Receiver, bounded, unbounded};
use ring::{aead, digest};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

const SECRET: &str = "0123456789abcdef0123456789abcdef0123456789abcdef";
const FREE: &str = "account:zai-start-plan";
const PAID: &str = "account:zai-individual-coding-plan";

struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!("syntra-account-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn sign_in(&self, values: &[(&str, &str)]) {
        let sealed: serde_json::Map<_, _> = values.iter().map(|(name, value)| (name.to_string(), seal(value).into())).collect();
        std::fs::write(self.0.join("secret"), SECRET).unwrap();
        std::fs::write(self.0.join("credentials.json"), Value::from(sealed).to_string()).unwrap();
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn key() -> Vec<u8> {
    digest::digest(&digest::SHA256, SECRET.as_bytes()).as_ref().to_vec()
}

fn seal(text: &str) -> String {
    let sealing = aead::LessSafeKey::new(aead::UnboundKey::new(&aead::AES_256_GCM, &key()).unwrap());
    let mut bytes = text.as_bytes().to_vec();
    let tag = sealing.seal_in_place_separate_tag(aead::Nonce::assume_unique_for_key([7; 12]), aead::Aad::empty(), &mut bytes).unwrap();
    let fingerprint: String = digest::digest(&digest::SHA256, &key()).as_ref()[..12].iter().map(|byte| format!("{byte:02x}")).collect();
    format!("enc:v2:env:{fingerprint}:{}.{}.{}", URL_SAFE_NO_PAD.encode([7; 12]), URL_SAFE_NO_PAD.encode(tag), URL_SAFE_NO_PAD.encode(bytes))
}

fn exchange(origin: &str) -> Exchange {
    Exchange::at(origin, "4.2.4", false)
}

fn request(provider: &str, extra: Value) -> String {
    let mut params = json!({"requestId":"r","sessionId":"s","providerId":provider,"reason":"model-request"});
    params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    format!("{}\n", json!({"id":"host-1","method":"interaction/requestProviderRuntimeHeaders","params":params}))
}

fn through(bridge: Bridge, input: String) -> (String, Receiver<Value>, Receiver<()>) {
    let (sender, answers) = unbounded();
    let (configured, settled) = bounded(0);
    let reply = move |bytes: Vec<u8>| {
        assert_eq!(bytes.last(), Some(&b'\n'));
        sender.send(serde_json::from_slice(&bytes).unwrap()).unwrap();
    };
    let mut passed = String::new();
    Filter::new(input.as_bytes(), Arc::new(bridge), configured, Arc::new(reply)).read_to_string(&mut passed).unwrap();
    (passed, answers, settled)
}

fn answer(folder: &Folder, origin: &str, input: String) -> Value {
    let (passed, answers, _) = through(Bridge::with(folder.0.clone(), exchange(origin), vec![FREE, PAID]), input);
    assert!(passed.is_empty());
    answers.recv_timeout(Duration::from_secs(20)).unwrap()
}

fn service(listed: Value, enabled: bool) -> (String, Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let (sender, seen) = unbounded();
    std::thread::spawn(move || {
        for (serial, stream) in listener.incoming().enumerate() {
            let mut stream = BufReader::new(stream.unwrap());
            let (mut head, mut length) = (String::new(), 0);
            stream.read_line(&mut head).unwrap();
            let mut authorization = String::new();
            loop {
                let mut line = String::new();
                stream.read_line(&mut line).unwrap();
                let lower = line.to_ascii_lowercase();
                if let Some(value) = lower.strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
                if lower.starts_with("authorization:") {
                    authorization = line[14..].trim().to_owned();
                }
                if line.trim().is_empty() {
                    break;
                }
            }
            let mut body = vec![0; length];
            stream.read_exact(&mut body).unwrap();
            let request = head.rsplit_once(' ').unwrap().0.to_owned();
            let data = match request.as_str() {
                "GET /api/biz/customer/getCustomerInfo" => json!({"organizations":[{"organizationId":"org-1","projects":[{"projectId":"proj-1"}]}]}),
                "GET /api/biz/v1/organization/org-1/projects/proj-1/api_keys" => listed.clone(),
                "POST /api/biz/v1/organization/org-1/projects/proj-1/api_keys" => json!({"apiKey":"created"}),
                "GET /api/biz/subscription/list" => json!([{"productName":"GLM Coding Lite","status":"VALID","inCurrentPeriod":true}]),
                _ => json!({"enable":enabled,"accessToken":format!("issued-{serial}"),"tokenType":"Bearer","expiresIn":3600}),
            };
            let reply = json!({"code":200,"data":data}).to_string();
            sender.send(format!("{request} [{authorization}] {}", String::from_utf8(body).unwrap())).unwrap();
            write!(stream.get_mut(), "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{reply}", reply.len()).unwrap();
        }
    });
    (origin, seen)
}

fn paid_folder(login: &str) -> Folder {
    let folder = Folder::new();
    folder.sign_in(&[("oauth:zai:access_token", login), ("account-provider:account:zai-individual-coding-plan:identity", "person")]);
    folder
}

#[test]
fn only_the_matching_key_opens_a_stored_value() {
    let sealed = seal("value");
    assert!(decrypt(&key(), &sealed).is_some_and(|secret| secret.expose() == "value"));
    assert!(decrypt(&[1; 32], &sealed).is_none());
    assert!(decrypt(&key(), &sealed.replace("enc:v2:env:", "enc:v2:os:")).is_none());
    assert!(decrypt(&key(), &format!("{sealed}A")).is_none());
}

#[test]
fn a_free_plan_request_is_answered_without_reaching_the_application() {
    let folder = Folder::new();
    folder.sign_in(&[("zcodejwttoken", "free-token")]);
    let reply = answer(&folder, "http://127.0.0.1:9", request(FREE, json!({})));
    assert_eq!(reply, json!({"id":"host-1","result":{"headersApplied":true,"requestAuth":{"apiKey":"free-token"}}}));
}

#[test]
fn verification_and_missing_sign_in_are_refused() {
    let folder = Folder::new();
    folder.sign_in(&[("zcodejwttoken", "free-token")]);
    let reply = answer(&folder, "http://127.0.0.1:9", request(FREE, json!({"reason":"captcha-retry"})));
    assert_eq!(reply["result"], json!({"headersApplied":false,"errorMessage":"ZCode security verification is required."}));
    std::fs::remove_file(folder.0.join("credentials.json")).unwrap();
    for provider in [FREE, PAID, "account:other"] {
        let reply = answer(&folder, "http://127.0.0.1:9", request(provider, json!({})));
        assert_eq!(reply["result"]["headersApplied"], false);
        assert!(reply["result"]["errorMessage"].as_str().unwrap().contains("sign in"));
    }
}

#[test]
fn other_output_passes_through_unchanged_in_order() {
    let long = format!("{{\"text\":\"{} syntra-account requestProviderRuntimeHeaders\"}}\n", "x".repeat(200_000));
    let quoted = format!("{}\n", json!({"method":"session/event","params":{"text":"interaction/requestProviderRuntimeHeaders syntra-account"}}));
    let input = format!("{{\"id\":1}}\n{{\"id\":\"syntra-account\",\"result\":{{}}}}\n{long}{quoted}not json syntra-account\ntail");
    let folder = Folder::new();
    let (passed, answers, settled) = through(Bridge::with(folder.0.clone(), exchange("http://127.0.0.1:9"), vec![FREE]), input);
    assert_eq!(passed, format!("{{\"id\":1}}\n{long}{quoted}not json syntra-account\ntail"));
    assert!(answers.try_recv().is_err());
    assert!(settled.recv_timeout(Duration::from_secs(1)).is_err_and(|error| error.is_disconnected()));
}

#[test]
fn the_account_message_names_plans_without_any_token() {
    let folder = Folder::new();
    folder.sign_in(&[("zcodejwttoken", "free-token")]);
    let bytes = Bridge::with(folder.0.clone(), exchange("http://127.0.0.1:9"), vec![FREE]).greeting();
    let frame: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(frame["params"]["providers"], json!({FREE:{"access":{"type":"zhipu-account","entitled":true}}}));
    assert_eq!(frame["params"]["states"], json!({FREE:{"availability":"available","entitled":true,"current":true}}));
    assert!(!String::from_utf8(bytes).unwrap().contains("free-token"));
}

#[test]
fn a_paid_plan_uses_a_cached_project_token_until_it_is_rejected() {
    let folder = paid_folder("login-cached");
    let (origin, seen) = service(json!([{"name":"other","apiKey":"no"},{"name":"zcode-api-key","apiKey":"listed"}]), true);
    let first = answer(&folder, &origin, request(PAID, json!({})))["result"]["requestAuth"].clone();
    let paid = Store::new(folder.0.clone()).paid().unwrap();
    assert_eq!((&first["apiKeyId"], &first["accountScope"]), (&json!("listed"), &json!(scope(&paid))));
    let keys = "/api/biz/v1/organization/org-1/projects/proj-1/api_keys";
    let calls: Vec<_> = seen.try_iter().collect();
    assert_eq!(calls, ["GET /api/biz/customer/getCustomerInfo [login-cached] ".to_owned(), format!("GET {keys} [Bearer login-cached] "), format!("POST {keys}/listed/access_tokens [Bearer login-cached] {}", json!({"clientType":"zcode","clientVersion":"4.2.4"})),]);
    assert_eq!(answer(&folder, &origin, request(PAID, json!({"expectedAccountScope":scope(&paid)})))["result"]["requestAuth"], first);
    assert!(seen.try_recv().is_err());
    let rejected = json!({"expectedAccountScope":scope(&paid),"rejectedProjectTokenFingerprint":sha256(first["apiKey"].as_str().unwrap())});
    let renewed = answer(&folder, &origin, request(PAID, rejected))["result"]["requestAuth"].clone();
    assert_ne!(renewed["apiKey"], first["apiKey"]);
    assert_eq!(answer(&folder, &origin, request(PAID, json!({"expectedAccountScope":"0".repeat(64)})))["result"]["headersApplied"], false);
}

#[test]
fn a_paid_plan_is_offered_only_with_an_active_subscription() {
    let (origin, seen) = service(json!([]), true);
    let folder = paid_folder("login-entitled");
    let paid = Store::new(folder.0.clone()).paid().unwrap();
    assert!(exchange(&origin).entitled(&paid));
    assert!(seen.try_iter().any(|call| call.starts_with("POST") && call.ends_with(&json!({"name":"zcode-api-key","usageScene":1}).to_string())));
    let (origin, _) = service(json!([]), false);
    let folder = paid_folder("login-disabled");
    assert!(!exchange(&origin).entitled(&Store::new(folder.0.clone()).paid().unwrap()));
    let folder = paid_folder("login-offline");
    assert!(!exchange("http://127.0.0.1:9").entitled(&Store::new(folder.0.clone()).paid().unwrap()));
}

#[test]
fn the_installed_version_comes_from_the_application_archive() {
    let folder = Folder::new();
    let archive = folder.0.join("app.asar");
    let write = |version: &str| {
        let manifest = json!({"name":"app","version":version}).to_string();
        let index = json!({"files":{"a":{"files":{}},"package.json":{"size":manifest.len(),"offset":"3"}}}).to_string();
        let padded = index.len().next_multiple_of(4) as u32;
        let mut bytes: Vec<u8> = [4, padded + 8, padded + 4, index.len() as u32].iter().flat_map(|word: &u32| word.to_le_bytes()).collect();
        bytes.extend(index.as_bytes());
        bytes.resize(16 + padded as usize, 0);
        bytes.extend(b"abc");
        bytes.extend(manifest.as_bytes());
        std::fs::write(&archive, bytes).unwrap();
    };
    write("4.2.4");
    assert_eq!(packaged_version(&archive).as_deref(), Some("4.2.4"));
    write("4.2.4\r\nX: y");
    assert_eq!(packaged_version(&archive), None);
    std::fs::write(&archive, b"short").unwrap();
    assert_eq!(packaged_version(&archive), None);
}

#[test]
fn accounts_stay_in_folders_owned_by_the_application() {
    let home = std::env::temp_dir().join("home");
    let launch = |dir: Option<PathBuf>| Launch {
        program: Program::Named("zcode".into()),
        args: vec!["zcode.cjs".into(), "login".into(), "zai".into(), "--no-browser".into()],
        cwd: String::new(),
        env: vec![("ZCODE_DATA_BASE_DIR".into(), dir.map(|dir| dir.to_string_lossy().into_owned()))],
    };
    assert_eq!(folder(&launch(None), &home), home.join(".syntra/zcode"));
    assert_eq!(folder(&launch(Some(home.join("elsewhere"))), &home), home.join(".syntra/zcode"));
    let profile = home.join(".syntra/profiles/zcode-0000000000000001");
    assert_eq!(folder(&launch(Some(profile.clone())), &home), profile.join("account"));
    assert!(is_login(&launch(None)));
    let mut other = launch(None);
    other.args.pop();
    assert!(!is_login(&other));
}
