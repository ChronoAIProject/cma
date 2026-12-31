use cma_sandbox_domain::connection_scope::connection_matches_scope;

#[test]
fn connection_names_and_membership_preserve_the_existing_scope() {
    let services = ["other", "github", "calendar"];
    assert!(connection_matches_scope(
        "github",
        b"fixture-key_9",
        &services
    ));
    assert!(!connection_matches_scope(
        "git",
        b"fixture-key_9",
        &services
    ));
    assert!(!connection_matches_scope(
        "github",
        b"fixture.key",
        &services
    ));
    assert!(!connection_matches_scope("github", b"fixture-key", &[]));
    assert!(connection_matches_scope("github", &[b'a'; 128], &services));
    assert!(!connection_matches_scope("github", &[b'a'; 129], &services));
    assert!(!connection_matches_scope("github", &[], &services));
    assert!(!connection_matches_scope(
        "github",
        "é".as_bytes(),
        &services
    ));
}
