use cma_runtime::browser_policy::{
    browser_evict, browser_launch, browser_needs_start, browser_runtime_matches, BrowserLaunch,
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
