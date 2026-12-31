use super::*;

#[test]
fn destinations_and_issue_fields_are_restricted_to_build_and_os_metadata() {
    assert_eq!(Destination::Repository.url(Lang(false), ""), "https://github.com/brano-san/syntra");
    assert_eq!(Destination::Notes.url(Lang(true), ""), TAG.map_or_else(|| format!("{HOME}/releases"), |t| format!("{HOME}/releases/tag/{t}")));
    for ru in [false, true] {
        let issue = Destination::Issue.url(Lang(ru), "10.0.26000-user/path&foo");
        assert!(issue.starts_with(&format!("{HOME}/issues/new?body=Syntra%20{}", env!("CARGO_PKG_VERSION"))));
        assert!(issue.contains("10.0.26000") && issue.contains(std::env::consts::ARCH));
        assert!(!issue.contains("user") && !issue.contains("foo"));
        assert_eq!(issue.matches("%23%23%20").count(), 3);
    }
}
