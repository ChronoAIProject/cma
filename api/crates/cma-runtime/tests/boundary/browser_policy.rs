use cma_runtime::browser_policy::{
    browser_evict, browser_launch, browser_mediator_code, browser_needs_start, browser_reply,
    browser_reply_remaining, browser_runtime_matches, BrowserLaunch, BrowserReply,
};

#[test]
fn runtime_identity_uses_both_names_and_generation() {
    let matches = |sandbox: &str, generation, boot: &str| {
        browser_runtime_matches(
            sandbox.as_bytes(),
            b"sandbox",
            generation,
            7,
            boot.as_bytes(),
            b"boot",
        )
    };
    assert!(matches("sandbox", 7, "boot"));
    assert!(!matches("sandbox-other", 7, "boot"));
    assert!(!matches("sandbox", 6, "boot"));
    assert!(!matches("sandbox", 7, "boot-other"));
}

#[test]
fn absent_agent_is_refused_before_capacity() {
    assert_eq!(browser_launch(false, 0), BrowserLaunch::AgentAbsent);
    assert_eq!(browser_launch(false, 1), BrowserLaunch::AgentAbsent);
    assert_eq!(browser_launch(true, 1), BrowserLaunch::Capacity);
    assert_eq!(browser_launch(true, 0), BrowserLaunch::Start);
}

#[test]
fn only_closed_or_successfully_disabled_mediators_are_evicted() {
    assert!(browser_evict(true, false, false));
    assert!(browser_evict(false, true, true));
    assert!(!browser_evict(false, true, false));
    assert!(!browser_evict(false, false, true));
}

#[test]
fn enable_starts_only_without_an_instance() {
    assert!(browser_needs_start(true, false));
    assert!(!browser_needs_start(true, true));
    assert!(!browser_needs_start(false, false));
    assert!(!browser_needs_start(false, true));
}

#[test]
fn mediator_limit_saturates_at_the_exact_cap() {
    assert_eq!(browser_reply_remaining(0), 360_000);
    assert_eq!(browser_reply_remaining(359_999), 1);
    assert_eq!(browser_reply_remaining(360_000), 0);
    assert_eq!(browser_reply_remaining(u64::MAX), 0);
}

#[test]
fn only_current_mediator_reply_is_used() {
    assert_eq!(browser_reply(7, 6), BrowserReply::IgnoreOlder);
    assert_eq!(browser_reply(7, 7), BrowserReply::Current);
    assert_eq!(browser_reply(7, 8), BrowserReply::Refuse);
    assert_eq!(browser_reply(u64::MAX, u64::MAX), BrowserReply::Current);
}

#[test]
fn mediator_errors_have_fixed_public_codes() {
    for (input, expected) in [
        ("browser_control_conflict", "browser_control_conflict"),
        ("browser_operation_unknown", "browser_control_conflict"),
        ("browser_identity", "browser_identity"),
        ("browser_control_invalid", "browser_control_invalid"),
        ("browser_input_invalid", "browser_control_invalid"),
        ("browser_identity/extra", "browser_disconnected"),
        ("", "browser_disconnected"),
    ] {
        assert_eq!(browser_mediator_code(input.as_bytes()), expected);
    }
}
