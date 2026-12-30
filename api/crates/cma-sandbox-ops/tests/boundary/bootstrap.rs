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
