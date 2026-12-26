use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

const HELPER_TARGET: &str = "x86_64-unknown-linux-musl";
const HELPER_SOURCES: [&str; 2] = ["syntra-core", "syntra-host"];
const OUTER_BUILD_ENV: [&str; 6] = ["RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "CARGO_BUILD_RUSTFLAGS", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_TARGET"];
const DELAYED_LIBRARIES: [&str; 12] = ["d3d11", "dcomp", "dwrite", "dwmapi", "imm32", "ole32", "oleaut32", "shell32", "combase", "uiautomationcore", "propsys", "bcrypt"];

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
const RT_VERSION: u16 = 16;
const RT_MANIFEST: u16 = 24;
const MOVEABLE_DISCARDABLE: u16 = 0x1010;
const MOVEABLE_PURE_DISCARDABLE: u16 = 0x1030;
const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity type="win32" name="Syntra.Desktop" version="VERSION" processorArchitecture="amd64"/>
  <description>Syntra</description>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges><requestedExecutionLevel level="asInvoker" uiAccess="false"/></requestedPrivileges></security></trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application><supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/></application></compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings><longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware></windowsSettings></application>
</assembly>
"#;

fn main() -> Result<(), Box<dyn Error>> {
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").ok_or("missing CARGO_MANIFEST_DIR")?).join("../..");
    let out = PathBuf::from(env::var_os("OUT_DIR").ok_or("missing OUT_DIR")?);
    println!("cargo:rerun-if-changed=build.rs");
    let windows = env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    embed_helper(&root, &out, windows)?;
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        for library in DELAYED_LIBRARIES {
            println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{library}.dll");
        }
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
        println!("cargo:rustc-link-arg-bins=/IGNORE:4199");
        let icon = root.join("assets/icon/syntra.ico");
        println!("cargo:rerun-if-changed={}", icon.display());
        let mut resources = icon_resources(&fs::read(&icon)?);
        version_resources(&mut resources);
        let compiled = out.join("syntra.res");
        fs::write(&compiled, resources)?;
        println!("cargo:rustc-link-arg-bins={}", compiled.display());
    }
    Ok(())
}

fn embed_helper(root: &Path, out: &Path, windows: bool) -> Result<(), Box<dyn Error>> {
    println!("cargo:rerun-if-env-changed=SYNTRA_HOSTD");
    println!("cargo:rerun-if-env-changed=SYNTRA_REQUIRE_HOSTD");
    let given = env::var_os("SYNTRA_HOSTD").map(PathBuf::from);
    if let Some(path) = &given {
        println!("cargo:rerun-if-changed={}", path.display());
    }
    let helper = match given {
        Some(path) => Some(path),
        None if windows => build_helper(root),
        None => None,
    };
    if helper.is_none() && windows && env::var_os("SYNTRA_REQUIRE_HOSTD").is_some() {
        return Err("the Linux helper is required but was not built".into());
    }
    let code = match helper {
        Some(path) => {
            let copy = out.join("syntra-hostd");
            fs::copy(path, &copy)?;
            format!("pub const LINUX_HELPER: Option<&[u8]> = Some(include_bytes!({copy:?}));\n")
        }
        None => "pub const LINUX_HELPER: Option<&[u8]> = None;\n".into(),
    };
    Ok(fs::write(out.join("helper.rs"), code)?)
}

fn build_helper(root: &Path) -> Option<PathBuf> {
    for name in HELPER_SOURCES {
        for input in ["Cargo.toml", "src"] {
            println!("cargo:rerun-if-changed={}", root.join("crates").join(name).join(input).display());
        }
    }
    let target = env::var_os("CARGO_TARGET_DIR").map_or_else(|| root.join("target"), PathBuf::from).join("linux-helper");
    let mut cargo = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    cargo.current_dir(root).args(["build", "--quiet", "--locked", "-p", "syntra-host", "--bin", "syntra-hostd", "--profile", "helper", "--target", HELPER_TARGET, "--target-dir"]).arg(&target);
    for name in OUTER_BUILD_ENV {
        cargo.env_remove(name);
    }
    match cargo.status() {
        Ok(status) if status.success() => Some(target.join(HELPER_TARGET).join("helper").join("syntra-hostd")),
        other => {
            println!("cargo:warning=the Linux helper was not built ({other:?}), WSL targets will be unavailable; run: rustup target add {HELPER_TARGET}");
            None
        }
    }
}

fn resource(out: &mut Vec<u8>, kind: u16, id: u16, flags: u16, data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&32u32.to_le_bytes());
    [0xFFFF, kind, 0xFFFF, id].iter().for_each(|v: &u16| out.extend_from_slice(&v.to_le_bytes()));
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&[0; 10]);
    out.extend_from_slice(data);
    out.resize(out.len().next_multiple_of(4), 0);
}

fn icon_resources(ico: &[u8]) -> Vec<u8> {
    let u16_at = |i: usize| u16::from_le_bytes([ico[i], ico[i + 1]]);
    let u32_at = |i: usize| u32::from_le_bytes([ico[i], ico[i + 1], ico[i + 2], ico[i + 3]]) as usize;
    let count = u16_at(4);
    let mut res = Vec::new();
    resource(&mut res, 0, 0, 0, &[]);
    let mut group: Vec<u8> = [0u16, 1, count].iter().flat_map(|v| v.to_le_bytes()).collect();
    for id in 1..=count {
        let e = 6 + 16 * (id as usize - 1);
        let (size, offset) = (u32_at(e + 8), u32_at(e + 12));
        resource(&mut res, RT_ICON, id, MOVEABLE_DISCARDABLE, &ico[offset..offset + size]);
        group.extend_from_slice(&ico[e..e + 4]);
        group.extend_from_slice(&u16_at(e + 4).max(1).to_le_bytes());
        group.extend_from_slice(&ico[e + 6..e + 12]);
        group.extend_from_slice(&id.to_le_bytes());
    }
    resource(&mut res, RT_GROUP_ICON, 1, MOVEABLE_PURE_DISCARDABLE, &group);
    res
}

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

fn version_node(key: &str, value: &[u8], value_len: u16, text: bool, children: &[Vec<u8>]) -> Vec<u8> {
    let mut b = vec![0; 2];
    b.extend_from_slice(&value_len.to_le_bytes());
    b.extend_from_slice(&(text as u16).to_le_bytes());
    b.extend(utf16(key));
    b.resize(b.len().next_multiple_of(4), 0);
    b.extend_from_slice(value);
    for c in children {
        b.resize(b.len().next_multiple_of(4), 0);
        b.extend_from_slice(c);
    }
    let len = b.len() as u16;
    b[..2].copy_from_slice(&len.to_le_bytes());
    b
}

fn version_resources(res: &mut Vec<u8>) {
    let part = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
    let (major, minor, patch) = (part("CARGO_PKG_VERSION_MAJOR"), part("CARGO_PKG_VERSION_MINOR"), part("CARGO_PKG_VERSION_PATCH"));
    let version = format!("{major}.{minor}.{patch}.0");
    let fixed: Vec<u8> = [0xFEEF_04BD, 0x0001_0000, major << 16 | minor, patch << 16, major << 16 | minor, patch << 16, 0x3F, 0, 0x0004_0004, 1, 0, 0, 0].iter().flat_map(|v: &u32| v.to_le_bytes()).collect();
    let strings: Vec<Vec<u8>> = [
        ("CompanyName", "Syntra"),
        ("FileDescription", "Syntra"),
        ("FileVersion", version.as_str()),
        ("InternalName", "syntra"),
        ("LegalCopyright", "Copyright (c) 2026 Andrey, MIT License"),
        ("OriginalFilename", "syntra.exe"),
        ("ProductName", "Syntra"),
        ("ProductVersion", version.as_str()),
    ]
    .iter()
    .map(|(k, v)| version_node(k, &utf16(v), v.encode_utf16().count() as u16 + 1, true, &[]))
    .collect();
    let table = version_node("040904B0", &[], 0, true, &strings);
    let string_info = version_node("StringFileInfo", &[], 0, true, &[table]);
    let translation = version_node("Translation", &[0x09, 0x04, 0xB0, 0x04], 4, false, &[]);
    let var_info = version_node("VarFileInfo", &[], 0, true, &[translation]);
    let root = version_node("VS_VERSION_INFO", &fixed, fixed.len() as u16, false, &[string_info, var_info]);
    resource(res, RT_VERSION, 1, MOVEABLE_PURE_DISCARDABLE, &root);
    resource(res, RT_MANIFEST, 1, MOVEABLE_PURE_DISCARDABLE, MANIFEST.replace("VERSION", &version).as_bytes());
}
