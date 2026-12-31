use super::*;

#[test]
fn cache_bounds_entries_and_bytes_and_releases_stale_previews() {
    let mut cache = PreviewCache::default();
    let file = |i: usize| TargetPath { target: Target::Local, path: format!("path-{i}").into() };
    let item = |bytes| Cached { profile: 1, format: Format::Claude, size: 1, modified_ms: 0, deferred_title: false, row: Err(Error::InvalidData), bytes, seen: true };
    for i in 0..=MAX_FILES {
        cache.insert(file(i), item(512));
    }
    assert_eq!(cache.entries.len(), MAX_FILES);
    cache.retain_seen();
    cache.insert(file(0), item(800));
    cache.retain_seen();
    assert_eq!(cache.entries.len(), 1);
    assert_eq!(cache.bytes, 800);
    cache.insert(file(1), item(MAX_LIST_BYTES));
    assert_eq!(cache.entries.len(), 1);
}
