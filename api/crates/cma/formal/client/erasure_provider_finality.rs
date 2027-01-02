use cma::store::account_erasure::erasure_finality_rules::*;
use vstd::prelude::*;

verus! {

fn only_two_issuer_refusals_converge() {
    let missing = issuer_revoke_acknowledged(Some(404));
    let conflict = issuer_revoke_acknowledged(Some(409));
    let denied = issuer_revoke_acknowledged(Some(403));
    let gone = issuer_revoke_acknowledged(Some(410));
    let unavailable = issuer_revoke_acknowledged(None);
    assert(missing && conflict && !denied && !gone && !unavailable); // checks account_issuer_revoke_rule with only_two_issuer_refusals_converge in store::account_erasure::executor::providers::tests::revocation_only_acknowledges_missing_or_conflict
}

fn a_clear_sandbox_does_not_complete_the_account() {
    let sandbox = credential_step(true, false);
    let owner = credential_step(true, true);
    let active_sandbox = credential_step(false, false);
    let active_owner = credential_step(false, true);
    assert(sandbox is RetainSandbox && owner is Complete && active_sandbox is RevokeAndWait && active_owner is RevokeAndWait); // checks account_credential_step_rule with a_clear_sandbox_does_not_complete_the_account in store::account_erasure::executor::providers::tests::only_the_final_owner_read_completes_credential_erasure
}

fn empty_continuation_does_not_prove_object_absence() {
    let full = object_page(1, Some(4u64));
    let next = object_page(0, Some(9u64));
    let done = object_page::<u64>(0, None);
    assert(full is Objects && (next matches ObjectPage::Continue(cursor) && cursor == 9) && done is Complete); // checks account_object_page_rule with empty_continuation_does_not_prove_object_absence in store::account_erasure::executor::objects::tests::only_the_final_empty_page_finishes_object_listing
}

fn object_delete_needs_the_provider_capability() {
    let allowed = object_delete_allowed(true);
    let unsupported = object_delete_allowed(false);
    assert(allowed && !unsupported); // checks account_object_delete_rule with object_delete_needs_the_provider_capability in store::account_erasure::executor::objects::tests::only_the_final_empty_page_finishes_object_listing
}

fn gateway_census_counts_both_kinds_or_refuses_overflow() {
    let both = gateway_total(2, 3);
    let bound = gateway_total(u64::MAX - 1, 1);
    let overflow = gateway_total(u64::MAX, 1);
    assert(both == Some(5u64) && bound == Some(u64::MAX) && overflow.is_none()); // checks account_gateway_total_rule with gateway_census_counts_both_kinds_or_refuses_overflow in store::account_erasure::executor::gateway::tests::gateway_census_includes_channels_and_refuses_overflow
}

}
