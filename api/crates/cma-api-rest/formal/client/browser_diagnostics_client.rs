use cma_api_rest::browser_diagnostics_rules::{browser_admission, BrowserAdmission};
use vstd::prelude::*;

verus! {

pub fn check_browser_admission(check: Result<u8, u8>) {
    let decision = browser_admission(check);
    let blocked = browser_admission(Err::<u8, _>(7u8));
    let granted = browser_admission(Ok::<_, u8>(4u8));
    assert(blocked == BrowserAdmission::Limited("1") && granted is Accept); // checks browser_admission_rule with browser_diagnostics_client::check_browser_admission in browser_diagnostics_preserve_rate_limit_before_body_read
    assert((decision is Accept) == check.is_ok());
    assert(check.is_err() ==> decision == BrowserAdmission::Limited("1"));
}

}
