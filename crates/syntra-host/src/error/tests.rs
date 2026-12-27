#![allow(clippy::unwrap_used)]
use super::*;
use syntra_core::phrase::pick;

fn texts(error: &HostError) -> [String; 2] {
    let source = error.to_string();
    let output = [false, true].map(|russian| pick(&source, russian).into_owned());
    assert_ne!(output[0], output[1]);
    for text in &output {
        assert!(!text.contains("private-token"));
        assert!(!text.chars().any(char::is_control));
    }
    output
}

#[test]
fn unknown_messages_and_forged_phrases_do_not_leak_paths_or_credentials() {
    for reason in ["/private-token/bin", "private-token", phrase!("private-token", "private-token")] {
        texts(&HostError::new(HostErrorKind::ForeignExecutable, reason));
        texts(&HostError::new(HostErrorKind::Io, reason));
    }
    let raw = io::Error::other("private-token");
    let host = HostError::from(raw);
    assert!(!host.message.contains("private-token"));
    texts(&host);
}

#[test]
fn known_reasons_survive_transport_in_both_languages() {
    for (error, en, ru) in [
        (HostError::new(HostErrorKind::Unsupported, "not a regular file"), "regular file", "обычный файл"),
        (HostError::new(HostErrorKind::TooLarge, "upload exceeds 64 MiB"), "64 MiB", "64 МиБ"),
        (HostError::new(HostErrorKind::Io, "WSL timeout"), "15 seconds", "15 секунд"),
        (HostError::new(HostErrorKind::Io, "Git worktree unavailable"), "Git worktree", "рабочая копия Git"),
        (HostError::new(HostErrorKind::NotFound, "node not found on PATH"), "Node.js", "Node.js"),
        (HostError::from(io::Error::from(io::ErrorKind::StorageFull)), "space", "места"),
        (HostError::from(FrameError::Version), "protocol", "протокола"),
    ] {
        let wire = postcard::to_stdvec(&error).unwrap();
        let [english, russian] = texts(&postcard::from_bytes(&wire).unwrap());
        assert!(english.contains(en), "{english}");
        assert!(russian.contains(ru), "{russian}");
    }
}
