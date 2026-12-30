use cma_auth::rules::{
    browser_login_identity_matches, browser_refresh_custody_matches, login_callback_accepts_attempt,
};

#[test]
fn browser_login_requires_both_exact_identities() {
    let original = [1; 32];
    let different = [2; 32];
    assert!(browser_login_identity_matches(
        &original, &original, "alice", "alice"
    ));
    assert!(!browser_login_identity_matches(
        &original, &different, "alice", "alice"
    ));
    assert!(!browser_login_identity_matches(
        &original, &original, "alice", "bob"
    ));
}

#[test]
fn refresh_keeps_the_prior_incarnation_and_token_custody() {
    assert!(browser_refresh_custody_matches(
        "original", "original", true, true
    ));
    assert!(!browser_refresh_custody_matches(
        "original",
        "replacement",
        true,
        true
    ));
    assert!(!browser_refresh_custody_matches(
        "original", "original", true, false
    ));
    assert!(browser_refresh_custody_matches(
        "original", "original", false, false
    ));
}

#[test]
fn account_callback_refuses_consumed_actor_link_attempts() {
    assert!(login_callback_accepts_attempt(true, true));
    assert!(!login_callback_accepts_attempt(false, true));
    assert!(login_callback_accepts_attempt(true, false));
    assert!(login_callback_accepts_attempt(false, false));
}
