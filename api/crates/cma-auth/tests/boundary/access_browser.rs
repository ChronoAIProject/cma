use cma_auth::access_browser::{browser_step, BrowserClaims, BrowserStep};

#[test]
fn only_ordinary_personal_access_for_the_same_client_can_omit_the_profile() {
    use BrowserStep::*;
    let provider = Some("a");
    assert_eq!(browser_step(None, None, None), Profile);
    assert_eq!(browser_step(provider, None, None), CheckPersonal);
    assert_eq!(browser_step(provider, Some(false), None), Profile);
    assert_eq!(browser_step(provider, Some(true), None), ReadClaims);
    assert_eq!(
        browser_step(provider, Some(true), Some(BrowserClaims::Unreadable)),
        Profile
    );
    for (token_type, client, no_confirmation, no_key, no_forwarding, expected) in [
        (Some("access"), Some("a"), true, true, true, Ordinary),
        (Some("access"), Some("b"), true, true, true, Profile),
        (Some("access"), None, true, true, true, Profile),
        (Some("refresh"), Some("a"), true, true, true, Profile),
        (None, Some("a"), true, true, true, Profile),
        (Some("access"), Some("a"), false, true, true, Profile),
        (Some("access"), Some("a"), true, false, true, Profile),
        (Some("access"), Some("a"), true, true, false, Profile),
    ] {
        let claims = Some(BrowserClaims::Parsed {
            token_type,
            client,
            no_confirmation,
            no_key,
            no_forwarding,
        });
        assert_eq!(browser_step(provider, Some(true), claims), expected);
        assert_eq!(browser_step(provider, Some(false), claims), Profile);
        assert_eq!(browser_step(None, Some(true), claims), Profile);
    }
}
