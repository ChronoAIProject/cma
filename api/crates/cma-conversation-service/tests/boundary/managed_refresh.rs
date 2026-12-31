#[test]
fn managed_refresh_keeps_boundary_and_cooldown() {
    use cma_conversation_service::managed_refresh::rules::{guidance, refresh_cooldown};

    assert!(guidance(None, b" ", &[]));
    assert!(!guidance(None, b"", &[]));
    assert!(!guidance(None, b"before\0after", &[]));
    assert!(guidance(None, "é".repeat(8192).as_bytes(), &[]));
    assert!(!guidance(None, "é".repeat(8193).as_bytes(), &[]));
    assert!(guidance(Some(1), b"guide", &vec!["old".into(); 8]));
    assert!(!guidance(Some(1), b"guide", &vec!["old".into(); 9]));
    assert!(!guidance(Some(1), b"guide", &["\0".into()]));
    assert!(!guidance(Some(0), b"guide", &[]));
    assert!(refresh_cooldown(Some((100, 99))));
    assert!(refresh_cooldown(Some((100, 129))));
    assert!(!refresh_cooldown(Some((100, 130))));
    assert!(!refresh_cooldown(None));
}
