use cma_auth::rules::guild_share_assertion_eligible;

#[test]
fn guild_share_requires_verified_unbound_person() {
    assert!(guild_share_assertion_eligible(true, true, false));
    assert!(!guild_share_assertion_eligible(true, true, true));
    assert!(!guild_share_assertion_eligible(true, false, false));
    assert!(!guild_share_assertion_eligible(false, true, false));
}
