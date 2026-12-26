#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Distro {
    pub registration: String,
    pub name: String,
    pub default_uid: u32,
    pub version: u32,
    pub state: String,
    pub default: bool,
}

#[cfg(windows)]
mod registry;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

#[cfg(any(windows, test))]
fn decode(bytes: &[u8]) -> String {
    let text = if bytes.contains(&0) || bytes.starts_with(&[255, 254]) { String::from_utf16_lossy(&bytes.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect::<Vec<_>>()) } else { String::from_utf8_lossy(bytes).into_owned() };
    text.trim_start_matches('\u{feff}').trim_matches(['\0', ' ', '\r', '\n', '\t']).to_owned()
}

#[cfg(any(windows, test))]
fn merge_states(rows: &mut [Distro], bytes: &[u8]) {
    for line in decode(bytes).lines() {
        let line = line.trim();
        let name = line.trim_start_matches('*').trim_start();
        let Some(row) = rows.iter_mut().filter(|row| name.strip_prefix(&row.name).is_some_and(|s| s.starts_with(char::is_whitespace))).max_by_key(|row| row.name.len()) else { continue };
        let rest = name[row.name.len()..].trim();
        if let Some((state, version)) = rest.rsplit_once(char::is_whitespace) {
            if version.parse::<u32>().is_ok() {
                row.state = state.trim().to_owned();
                row.default = line.starts_with('*');
            }
        }
    }
}

#[cfg(any(windows, test))]
fn args<'a>(name: &'a str, user: &'a str, command: &[&'a str]) -> Vec<&'a str> {
    ["-d", name, "-u", user, "--exec"].into_iter().chain(command.iter().copied()).collect()
}

#[cfg(any(windows, test))]
const INSTALL: &str = r#"set -eu
umask 077
root="$HOME/.local/share/syntra"
dir="$root/$1-$2"
mkdir -p "$dir" "$root/attachments"
tmp=$(mktemp "$dir/.host.XXXXXXXX")
trap 'rm -f -- "$tmp"' EXIT
cat > "$tmp"
test "$(sha256sum < "$tmp" | cut -d ' ' -f1)" = "$2"
chmod 0755 "$tmp"
dst="$dir/syntra-hostd"
mv -fT -- "$tmp" "$dst"
test "$(sha256sum < "$dst" | cut -d ' ' -f1)" = "$2"
for old in "$root"/*-*/syntra-hostd; do
    test -f "$old" || continue
    test "$old" != "$dst" || continue
    parent=${old%/*}
    test ! -L "$parent" || continue
    key=${parent##*/}
    hash=${key##*-}
    test "${#hash}" = 64 || continue
    case "$hash" in *[!0-9a-f]*) continue;; esac
    running=0
    for exe in /proc/[0-9]*/exe; do
        if test "$exe" -ef "$old"; then running=1; break; fi
    done
    if test "$running" = 0; then
        rm -f -- "$old" && rmdir -- "$parent" 2>/dev/null || :
    fi
done
printf '%s\n' "$dst"
"#;

#[cfg(any(windows, test))]
fn install_args<'a>(name: &'a str, user: &'a str, hash: &'a str) -> Result<Vec<&'a str>, crate::proto::HostError> {
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()) {
        return Err(crate::proto::HostError::new(crate::proto::HostErrorKind::Io, "invalid SHA-256"));
    }
    Ok(args(name, user, &["/bin/sh", "-c", INSTALL, "syntra-install", env!("CARGO_PKG_VERSION"), hash]))
}

#[cfg(test)]
mod tests;
