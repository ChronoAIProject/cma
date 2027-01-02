use cma_auth::access_browser::*;
use vstd::prelude::*;

verus! {
pub fn check_browser_step() {
    let absent = browser_step(None, None, None);
    let enabled = browser_step(Some("a"), None, None);
    let refused = browser_step(Some("a"), Some(false), None);
    let permitted = browser_step(Some("a"), Some(true), None);
    let bad = browser_step(Some("a"), Some(true), Some(BrowserClaims::Unreadable));
    assert(absent is Profile && refused is Profile && bad is Profile);
    assert(enabled is CheckPersonal && permitted is ReadClaims);
    let ordinary = BrowserClaims::Parsed {
        token_type: Some("access"), client: Some("a"),
        no_confirmation: true, no_key: true, no_forwarding: true,
    };
    let foreign = browser_step(Some("b"), Some(true), Some(ordinary));
    let restricted = browser_step(Some("a"), Some(false), Some(ordinary));
    let forwarded = browser_step(Some("a"), Some(true), Some(BrowserClaims::Parsed {
        token_type: Some("access"), client: Some("a"),
        no_confirmation: true, no_key: true, no_forwarding: false,
    }));
    assert(foreign is Profile && restricted is Profile && forwarded is Profile);
    let matching = browser_step(Some("a"), Some(true), Some(ordinary));
    assert(matching is Ordinary); // checks browser_step_rule with access_browser_client::check_browser_step in access_browser::only_ordinary_personal_access_for_the_same_client_can_omit_the_profile
}
}
