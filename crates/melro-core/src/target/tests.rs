use super::*;

fn facts(distro: &str, user: &str, uid: u32, home: &str) -> TargetFacts {
    TargetFacts { os: "linux".into(), distro: Some(distro.into()), user: user.into(), uid: Some(uid), home: home.into(), helper_version: "1".into() }
}

#[test]
fn a_renamed_distribution_is_the_same_target_but_another_user_is_not() {
    assert_eq!(Target::wsl("{1}", "Ubuntu", "ann"), Target::wsl("{1}", "Work", "ann"));
    assert_ne!(Target::wsl("{1}", "Ubuntu", "ann"), Target::wsl("{1}", "Ubuntu", "root"));
    assert_ne!(Target::wsl("{1}", "Ubuntu", "ann"), Target::wsl("{2}", "Ubuntu", "ann"));
}

#[test]
fn a_reinstalled_or_switched_distribution_is_refused() {
    let target = Target::wsl("{1}", "Ubuntu", "ann");
    let bound = facts("Ubuntu", "ann", 1000, "/home/ann");
    assert_eq!(target.accepts(None, &bound), Ok(()));
    assert_eq!(target.accepts(Some(&bound), &bound), Ok(()));
    assert_eq!(target.accepts(None, &facts("Debian", "ann", 1000, "/home/ann")), Err(TargetMismatch::Distro));
    assert_eq!(target.accepts(None, &facts("Ubuntu", "root", 0, "/root")), Err(TargetMismatch::User));
    assert_eq!(target.accepts(Some(&bound), &facts("Ubuntu", "ann", 1001, "/home/ann")), Err(TargetMismatch::User));
    assert_eq!(target.accepts(Some(&bound), &facts("Ubuntu", "ann", 1000, "/srv/ann")), Err(TargetMismatch::Home));
}
