use cma_auth::rules::{
    browser_login_identity_matches, browser_refresh_custody_matches, login_callback_accepts_attempt,
};
use vstd::prelude::*;

verus! {

pub fn check_browser_login_identity(stored: &[u8; 32], supplied: &[u8; 32], owner: &str, subject: &str) {
    let matched = browser_login_identity_matches(stored, supplied, owner, subject);
    let fixture = [1u8; 32];
    let different = [2u8; 32];
    let exact = browser_login_identity_matches(&fixture, &fixture, "owner", "owner");
    let other_subject = browser_login_identity_matches(&fixture, &fixture, "owner", "other");
    let other_digest = browser_login_identity_matches(&fixture, &different, "owner", "owner");
    proof {
        reveal_strlit("owner");
        reveal_strlit("other");
    }
    assert((matched ==> stored@ == supplied@ && owner@ == subject@) && exact && !other_subject && !other_digest); // checks browser_login_identity_rule with check_browser_login_identity in sign_in_boundary::browser_login_requires_both_exact_identities
}

pub fn check_browser_refresh_custody() {
    let retained = browser_refresh_custody_matches("original", "original", true, true);
    let too_late = browser_refresh_custody_matches("original", "original", true, false);
    let unrelated = browser_refresh_custody_matches("original", "replacement", false, true);
    let no_tokens = browser_refresh_custody_matches("original", "original", false, false);
    proof {
        reveal_strlit("original");
        reveal_strlit("replacement");
    }
    assert(retained && !too_late && !unrelated && no_tokens); // checks browser_refresh_custody_rule with check_browser_refresh_custody in sign_in_boundary::refresh_keeps_the_prior_incarnation_and_token_custody
}

pub fn check_login_callback_scope() {
    let resource_link = login_callback_accepts_attempt(true, true);
    let account_link = login_callback_accepts_attempt(false, true);
    let account_login = login_callback_accepts_attempt(false, false);
    let resource_login = login_callback_accepts_attempt(true, false);
    assert(resource_link && !account_link && account_login && resource_login); // checks login_callback_scope_rule with check_login_callback_scope in sign_in_boundary::account_callback_refuses_consumed_actor_link_attempts
}

}
