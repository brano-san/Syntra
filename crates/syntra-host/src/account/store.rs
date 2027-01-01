use super::install::{Install, hex};
use super::*;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::{
    aead, digest,
    rand::{SecureRandom, SystemRandom},
};
use std::collections::HashMap;
use std::io::{self, Read, Write};

const MAX_FILE: u64 = 1 << 20;
const PREFIX: &str = "enc:v2:env:";

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Secret(String);

impl Secret {
    pub fn new(value: &str) -> Option<Self> {
        let value = value.trim();
        (!value.is_empty() && value.len() <= 64 << 10 && !value.contains(char::is_control)).then(|| Self(value.to_owned()))
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

#[derive(Clone)]
pub(super) struct Paid {
    pub login: Secret,
    pub identity: String,
}

pub(super) struct Store {
    dir: PathBuf,
}

fn read(path: &Path) -> io::Result<String> {
    let mut text = String::new();
    std::fs::File::open(path)?.take(MAX_FILE).read_to_string(&mut text)?;
    Ok(text)
}

pub(super) fn decrypt(key: &[u8], value: &str) -> Option<Secret> {
    let (fingerprint, sealed) = value.strip_prefix(PREFIX)?.split_once(':')?;
    if fingerprint != &hex(digest::digest(&digest::SHA256, key).as_ref())[..24] {
        return None;
    }
    let mut parts = sealed.split('.').map(|part| URL_SAFE_NO_PAD.decode(part).ok());
    let (nonce, tag, mut text) = (parts.next()??, parts.next()??, parts.next()??);
    if parts.next().is_some() || tag.len() != aead::AES_256_GCM.tag_len() {
        return None;
    }
    text.extend(tag);
    let key = aead::LessSafeKey::new(aead::UnboundKey::new(&aead::AES_256_GCM, key).ok()?);
    let text = key.open_in_place(aead::Nonce::try_assume_unique_for_key(&nonce).ok()?, aead::Aad::empty(), &mut text).ok()?;
    Secret::new(std::str::from_utf8(text).ok()?)
}

impl Store {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn create(&self) -> Result<(), HostError> {
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&self.dir)?;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(self.dir.join("secret")) {
            Ok(mut file) => {
                let mut bytes = [0; 48];
                SystemRandom::new().fill(&mut bytes).map_err(|_| unsupported())?;
                file.write_all(URL_SAFE_NO_PAD.encode(bytes).as_bytes())?;
                Ok(())
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    pub fn login_env(&self, install: &Install) -> Result<Vec<(String, Option<String>)>, HostError> {
        let text = |path: PathBuf| path.into_os_string().into_string().map(Some).map_err(|_| HostError::new(HostErrorKind::Unsupported, "non-Unicode path"));
        Ok(vec![
            ("ZCODE_DATA_BASE_DIR".into(), text(self.dir.clone())?),
            ("ZCODE_STORAGE_DIR".into(), text(self.dir.join("storage"))?),
            ("ZCODE_CREDENTIALS_FILE".into(), text(self.dir.join("credentials.json"))?),
            ("ZCODE_CREDENTIAL_SECRET_FILE".into(), text(self.dir.join("secret"))?),
            ("ZCODE_CREDENTIAL_SECRET".into(), None),
            ("ZCODE_PERSONAL_PROVIDER_CONFIG_FILE".into(), text(self.dir.join("provider_config.json"))?),
            ("ZCODE_BUILTIN_PROVIDER_CONFIG_FILE".into(), Some(install.builtin.clone())),
            ("ZCODE_APP_VERSION".into(), Some(install.version.clone())),
        ])
    }

    fn load(&self, names: &[&str]) -> Vec<Option<Secret>> {
        let loaded = || {
            let key = digest::digest(&digest::SHA256, read(&self.dir.join("secret")).ok()?.as_bytes());
            let values: HashMap<String, String> = serde_json::from_str(&read(&self.dir.join("credentials.json")).ok()?).ok()?;
            Some(names.iter().map(|name| decrypt(key.as_ref(), values.get(*name)?)).collect())
        };
        loaded().unwrap_or_else(|| vec![None; names.len()])
    }

    pub fn free(&self) -> Option<Secret> {
        self.load(&["zcodejwttoken"]).pop()?
    }

    pub fn paid(&self) -> Option<Paid> {
        let mut values = self.load(&["oauth:zai:access_token", "account-provider:account:zai-individual-coding-plan:identity"]).into_iter();
        let (login, identity) = (values.next()??, values.next()??);
        Some(Paid { login, identity: identity.expose().to_owned() })
    }
}
