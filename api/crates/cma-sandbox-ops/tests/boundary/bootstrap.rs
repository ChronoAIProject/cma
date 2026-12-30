use cma_sandbox_ops::worker::bootstrap_rules::*;

#[test]
fn bootstrap_authority_rule() {
    assert!(bootstrap_authority(
        true,
        "sandbox",
        "sandbox",
        true,
        true,
        true,
        6,
        7,
        "op",
        Some(1)
    ));
    assert!(!bootstrap_authority(
        true,
        "foreign",
        "sandbox",
        true,
        true,
        true,
        6,
        7,
        "op",
        Some(1)
    ));
    assert!(!bootstrap_authority(
        true,
        "sandbox",
        "sandbox",
        true,
        true,
        true,
        8,
        7,
        "op",
        Some(1)
    ));
    assert!(!bootstrap_authority(
        true,
        "sandbox",
        "sandbox",
        true,
        true,
        true,
        0,
        7,
        "op",
        Some(1)
    ));
    assert!(!bootstrap_authority(
        true, "sandbox", "sandbox", true, true, true, 6, 7, "op", None
    ));
}

#[test]
fn bootstrap_binding_rule() {
    assert!(bootstrap_binding(Some(7), 7));
    assert!(!bootstrap_binding(None, 7));
    assert!(!bootstrap_binding(Some(6), 7));
}

#[test]
fn commit_valid_rule() {
    use cma_sandbox_ops::worker::initial_runtime::valid_commit;
    assert!(valid_commit(&"A0".repeat(20)));
    assert!(valid_commit(&"9f".repeat(32)));
    assert!(!valid_commit(&"a".repeat(39)));
    assert!(!valid_commit(&"g".repeat(40)));
    assert!(!valid_commit(&"é".repeat(20)));
}

#[test]
fn bootstrap_source_rule() {
    let pin = [b'A'; 40];
    let matching = [b'a'; 40];
    let different = [b'b'; 40];
    let source = BootstrapSource::Repository(Some(&pin));
    assert!(bootstrap_source(source, Some(&matching)));
    assert!(!bootstrap_source(source, Some(&different)));
    assert!(!bootstrap_source(source, None));
    assert!(bootstrap_source(
        BootstrapSource::Repository(Some(b"branch-tip")),
        Some(&different)
    ));
    assert!(bootstrap_source(BootstrapSource::PublicRepository, None));
    assert!(!bootstrap_source(
        BootstrapSource::NoSource,
        Some(&matching)
    ));
    assert!(bootstrap_source(BootstrapSource::NoSource, None));
}

#[test]
fn bootstrap_path_rule() {
    assert!(bootstrap_path("/home/cma/work", "/home/cma/work"));
    assert!(!bootstrap_path("/home/cma/foreign", "/home/cma/work"));
}

#[test]
fn bootstrap_image_rule() {
    assert_eq!(
        bootstrap_image(Some("trigger"), Some("profile"), false, true),
        Some(BootstrapImage::Machine("trigger"))
    );
    assert_eq!(
        bootstrap_image(None, Some("profile"), true, false),
        Some(BootstrapImage::Desktop("profile"))
    );
    assert_eq!(
        bootstrap_image(Some("trigger"), Some("profile"), false, false),
        None
    );
}

#[test]
fn lowercase_commit_rule() {
    assert!(lowercase_commit(&[b'a'; 40]));
    assert!(lowercase_commit(&[b'9'; 64]));
    assert!(!lowercase_commit(&[b'A'; 40]));
    assert!(!lowercase_commit(&[b'a'; 39]));
}

#[test]
fn snapshot_publication_rule() {
    let resolved = [b'a'; 40];
    let pin = [b'A'; 40];
    assert!(snapshot_publication(&resolved, Some(&pin), true));
    assert!(!snapshot_publication(&resolved, None, true));
    assert!(snapshot_publication(&resolved, Some(b"branch-tip"), false));
    assert!(!snapshot_publication(&resolved, Some(&[b'b'; 40]), false));
}

#[test]
fn public_snapshot_publication_rule() {
    let commit = "a".repeat(40);
    assert!(public_snapshot_publication(
        commit.as_bytes(),
        &commit,
        &commit,
        true,
        true
    ));
    assert!(!public_snapshot_publication(
        commit.as_bytes(),
        &commit,
        &commit,
        true,
        false
    ));
    assert!(!public_snapshot_publication(
        commit.as_bytes(),
        &commit,
        &commit,
        false,
        true
    ));
    assert!(!public_snapshot_publication(
        commit.as_bytes(),
        &commit,
        &"b".repeat(40),
        true,
        true
    ));
}

#[test]
fn workspace_profile_origin_rule() {
    assert_eq!(
        workspace_profile_origin(None, "profile", 7),
        InitialWorkspaceOrigin::Manual
    );
    assert_eq!(
        workspace_profile_origin(Some(("profile", 7)), "profile", 7),
        InitialWorkspaceOrigin::Profile
    );
    assert_eq!(
        workspace_profile_origin(Some(("wrong", 7)), "profile", 7),
        InitialWorkspaceOrigin::Refused
    );
    assert_eq!(
        workspace_profile_origin(Some(("profile", 6)), "profile", 7),
        InitialWorkspaceOrigin::Refused
    );
}
