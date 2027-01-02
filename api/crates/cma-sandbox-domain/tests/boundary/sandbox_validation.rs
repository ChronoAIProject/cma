use cma_sandbox_domain::{
    sandbox_validation::{
        sandbox_header, sandbox_tail, SandboxHeaderRefusal as Header, SandboxTailRefusal as Tail,
    },
    status::SandboxStatus,
};

#[test]
fn sandbox_header_keeps_error_precedence() {
    let failure = Some(&());
    let active = SandboxStatus::Active;
    assert_eq!(
        sandbox_header("\u{2003}", 0, 17, 0, active, failure),
        Err(Header::Name)
    );
    let name = "é".repeat(32);
    assert_eq!(
        sandbox_header(&name, 16, 17, 0, active, failure),
        Err(Header::Limits)
    );
    assert_eq!(
        sandbox_header(&name, 16, 16, 0, active, failure),
        Err(Header::Revision)
    );
    assert_eq!(
        sandbox_header(&name, 1, 16, 1, active, failure),
        Err(Header::Failure)
    );
    assert_eq!(sandbox_header::<()>(&name, 1, 16, 1, active, None), Ok(()));
    assert_eq!(
        sandbox_header(&name, 1, 16, 1, SandboxStatus::Failed, failure),
        Ok(())
    );
    assert_eq!(
        sandbox_header(&format!("{name}x"), 1, 1, 1, active, failure),
        Err(Header::Name)
    );
}

#[test]
fn sandbox_tail_keeps_error_precedence() {
    let runtime = Some(&());
    assert_eq!(
        sandbox_tail(SandboxStatus::Paused, runtime, Some("stamp"), Some("purge")),
        Err(Tail::Runtime)
    );
    assert_eq!(
        sandbox_tail::<()>(SandboxStatus::Retired, None, None, Some("purge")),
        Err(Tail::Retirement)
    );
    assert_eq!(
        sandbox_tail::<()>(SandboxStatus::Active, None, None, Some("purge")),
        Err(Tail::Purge)
    );
    assert_eq!(
        sandbox_tail::<()>(SandboxStatus::Retired, None, Some(""), Some("purge")),
        Ok(())
    );
}

#[test]
fn rotation_header_requires_original_sandbox_owner_and_profile() {
    use cma_sandbox_domain::sandbox_validation::rotation_sandbox_header;

    let digest = "0".repeat(64);
    assert!(rotation_sandbox_header(
        "sandbox", "owner", "profile", 1, &digest
    ));
    assert!(!rotation_sandbox_header(
        "sandbox", "\u{2003}", "profile", 1, &digest
    ));
    assert!(!rotation_sandbox_header(
        "sandbox", "owner", "profile", 0, &digest
    ));
    assert!(!rotation_sandbox_header(
        "sandbox",
        "owner",
        "profile",
        1,
        &"A".repeat(64)
    ));
}
