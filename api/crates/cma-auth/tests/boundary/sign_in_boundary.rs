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

#[test]
fn callback_code_keeps_provider_error_priority_and_original_text() {
    use cma_auth::login_callback_rules::{select_callback_code, CallbackCode};

    assert_eq!(
        select_callback_code(Some("access_denied"), Some(" code ")),
        CallbackCode::Cancelled
    );
    assert_eq!(
        select_callback_code(Some(""), None),
        CallbackCode::Cancelled
    );
    for blank in [None, Some(""), Some(" \u{2003}\t\r\n")] {
        assert_eq!(select_callback_code(None, blank), CallbackCode::Missing);
    }
    assert_eq!(
        select_callback_code(None, Some(" code ")),
        CallbackCode::Exchange(" code ")
    );
    assert_eq!(
        select_callback_code(None, Some("é")),
        CallbackCode::Exchange("é")
    );
}
