use cma_sandbox_domain::connection_scope::{connection_matches_scope, connection_text_is_valid};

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
    assert!(connection_text_is_valid(&[b'a'; 128]));
    assert!(!connection_text_is_valid(&[b'a'; 129]));
    assert!(!connection_text_is_valid(&[]));
    assert!(!connection_text_is_valid("é".as_bytes()));
}
