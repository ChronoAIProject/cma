use cma_sandbox_domain::connection_scope::connection_value_is_valid;

#[test]
fn connection_names_and_membership_preserve_the_existing_scope() {
    let services = ["other", "github", "calendar"];
    assert!(connection_value_is_valid(
        b"fixture-key_9",
        Some(("github", &services))
    ));
    assert!(!connection_value_is_valid(
        b"fixture-key_9",
        Some(("git", &services))
    ));
    assert!(!connection_value_is_valid(
        b"fixture.key",
        Some(("github", &services))
    ));
    assert!(!connection_value_is_valid(
        b"fixture-key",
        Some(("github", &[]))
    ));
    assert!(connection_value_is_valid(&[b'a'; 128], None));
    assert!(!connection_value_is_valid(&[b'a'; 129], None));
    assert!(!connection_value_is_valid(&[], None));
    assert!(!connection_value_is_valid("é".as_bytes(), None));
}
