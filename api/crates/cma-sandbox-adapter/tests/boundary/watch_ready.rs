use cma_sandbox_adapter::watch_ready_policy::*;

#[test]
fn named_watch_rules_keep_the_original_observations() {
    assert!(!readiness_watch_name_nonempty(""));
    assert!(readiness_watch_name_nonempty("member-1"));
    assert!(!readiness_watch_selector_allowed(""));
    assert!(readiness_watch_selector_allowed("member-λ"));
    for name in ["/member", "member/", "a=b", "a,b", "a\\b", "x\u{009f}"] {
        assert!(!readiness_watch_selector_allowed(name), "{name:?}");
    }
    assert_eq!(readiness_watch_resource_version(Some("123")), Some("123"));
    assert_eq!(readiness_watch_resource_version(Some("")), None);
    assert_eq!(readiness_watch_resource_version(None), None);
    assert!(readiness_watch_version_expired(410));
    assert!(!readiness_watch_version_expired(403));
    assert!(!readiness_watch_version_expired(503));
    for code in 0..=u32::from(char::MAX) {
        let Some(ch) = char::from_u32(code) else {
            continue;
        };
        assert_eq!(
            readiness_watch_selector_char(code),
            !matches!(ch, ',' | '=' | '\\' | '/') && !ch.is_control(),
            "{code:#x}",
        );
    }
    assert!(readiness_watch_exact_name("member-1", "member-1"));
    assert!(!readiness_watch_exact_name("member-2", "member-1"));
    assert!(readiness_watch_initial_bookmark(Some("true")));
    assert!(!readiness_watch_initial_bookmark(Some("false")));
    assert!(!readiness_watch_initial_bookmark(None));
    assert!(readiness_watch_clear_checkpoint(true, false));
    assert!(readiness_watch_clear_checkpoint(false, true));
    assert!(!readiness_watch_clear_checkpoint(false, false));
    assert!(readiness_watch_deleted_changed(true, true));
    assert!(readiness_watch_deleted_changed(false, false));
    assert!(!readiness_watch_deleted_changed(false, true));
    let previous = Some((Some("old-uid"), Some(1)));
    assert!(!readiness_watch_new_incarnation(
        previous,
        Some("old-uid"),
        Some(1)
    ));
    assert!(readiness_watch_new_incarnation(
        previous,
        Some("new-uid"),
        Some(1)
    ));
    assert!(readiness_watch_new_incarnation(
        previous,
        Some("old-uid"),
        Some(2)
    ));
    assert!(readiness_watch_new_incarnation(
        None,
        Some("old-uid"),
        Some(1)
    ));
    for seconds in [0, 1, 8, 289, 290, 291, u64::MAX] {
        assert_eq!(
            readiness_watch_timeout_secs(seconds),
            seconds.clamp(1, 290) as u32
        );
    }
}
