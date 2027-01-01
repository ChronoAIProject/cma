use cma_core_store::sandbox_custody_validation::{
    allows_decoded_agent_purge, allows_retained_revive_credential, ReviveCredentialCheck,
};
use vstd::prelude::*;

verus! {

fn purge_keeps_domain_refusal_and_sandbox_binding() {
    proof { reveal_strlit("sbx-a"); reveal_strlit("sbx-b"); }
    let closed = allows_decoded_agent_purge("sbx-a", "sbx-a", true,
        || -> (result: bool) ensures !result { false });
    let open = allows_decoded_agent_purge("sbx-a", "sbx-a", true,
        || -> (result: bool) ensures result { true });
    let foreign = allows_decoded_agent_purge("sbx-a", "sbx-b", true,
        || -> (result: bool) ensures !result { false });
    assert(closed && !open && !foreign); // checks decoded_agent_purge_rule with sandbox_custody_validation_client::purge_keeps_domain_refusal_and_sandbox_binding in turn_timeout_purge::purge_decoded_agent_requires_sandbox_and_timeout
}

fn revive_cannot_use_valid_source_to_bypass_another_connection() {
    let rejected = allows_retained_revive_credential(("sbx", "owner"), ("sbx", "owner"),
        |check: ReviveCredentialCheck| -> (result: bool)
        ensures result == !(check is Connection)
        { !matches!(check, ReviveCredentialCheck::Connection) });
    let accepted = allows_retained_revive_credential(("sbx", "owner"), ("sbx", "owner"),
        |_check: ReviveCredentialCheck| -> (result: bool) ensures result { true });
    assert(!rejected && accepted); // checks retained_revive_credential_rule with sandbox_custody_validation_client::revive_cannot_use_valid_source_to_bypass_another_connection in retained_revive_agents::retained_revive_source_authority_checks_original_binding
}

}
