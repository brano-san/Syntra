use super::*;

fn received(channel: &Channel, key: &str, token: &str) -> io::Result<Option<String>> {
    assert!(Channel::open_with(key, token)?.is_none());
    channel.wait()
}

#[test]
fn a_second_start_passes_its_token_to_the_window_that_owns_the_folder() -> io::Result<()> {
    let key = format!("token-{}", std::process::id());
    let channel = Channel::open_with(&key, "own")?.ok_or(io::ErrorKind::AlreadyExists)?;
    assert_eq!(received(&channel, &key, "token-3")?.as_deref(), Some("token-3"));
    assert_eq!(received(&channel, &key, "")?.as_deref(), Some(""));
    drop(UnixStream::connect_addr(&channel.1)?);
    assert_eq!(channel.wait()?.as_deref(), Some(""));
    let other = Channel::open_with(&format!("{key}-other"), "")?;
    assert!(other.is_some());
    drop(channel);
    assert!(Channel::open_with(&key, "closed")?.is_some());
    Ok(())
}

#[test]
fn a_malformed_token_is_dropped() -> io::Result<()> {
    let key = format!("malformed-{}", std::process::id());
    let channel = Channel::open_with(&key, "")?.ok_or(io::ErrorKind::AlreadyExists)?;
    assert_eq!(received(&channel, &key, "token\0")?.as_deref(), Some(""));
    assert_eq!(received(&channel, &key, &"x".repeat(5000))?.as_deref(), Some(""));
    Ok(())
}
