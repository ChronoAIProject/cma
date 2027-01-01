use cma_auth::account_access_rules::owner_refusal::*;
use vstd::prelude::*;

verus! {

pub fn check_owner_refusal(status: u16, enabled: bool) {
    let json = owner_refusal(status, enabled, true);
    let disabled = owner_refusal(404, false, false);
    let hidden = owner_refusal(404, true, false);
    let retry = owner_refusal(503, true, false);
    assert(disabled is Disabled && hidden is Account && retry is Retry);
    assert(json is KeepJson); // checks owner_refusal_rule with owner_refusal_client::check_owner_refusal in account_access::owner_link_refusals_distinguish_hidden_targets_and_disabled_authorization
}

}
