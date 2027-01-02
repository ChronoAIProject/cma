use cma::store::account_erasure::reference_rules::*;
use vstd::prelude::*;

verus! {

fn a_share_needs_the_matching_current_policy_or_no_root() {
    let standalone = share_policy_fence(None, false, 9);
    let unprotected = share_policy_fence(None, true, 9);
    let stale = share_policy_fence(Some(SharePolicyFacts { revision: 8, expected_sandbox: true, expected_owner: true }), true, 9);
    let current = share_policy_fence(Some(SharePolicyFacts { revision: 9, expected_sandbox: true, expected_owner: true }), true, 9);
    let foreign = share_policy_fence(Some(SharePolicyFacts { revision: 9, expected_sandbox: true, expected_owner: false }), false, 9);
    let overflow = share_policy_fence(Some(SharePolicyFacts { revision: i64::MAX as u64, expected_sandbox: true, expected_owner: true }), true, 9);
    assert(standalone is Standalone && unprotected is WrongPolicy && stale is WrongPolicy && (current matches SharePolicyFence::Advance(revision) && revision == 10) && foreign is WrongPolicy && overflow is RevisionUnavailable); // checks account_share_policy_fence_rule with a_share_needs_the_matching_current_policy_or_no_root in store::account_erasure::references::share_policy::tests::policy_fence_requires_the_actual_owner_root_and_revision
}

fn the_last_recipient_cannot_revoke_before_creation() {
    let older = share_revocation_timestamp(true, true, false, Some(8), Some(9));
    let equal = share_revocation_timestamp(true, true, false, Some(9), Some(9));
    let missing = share_revocation_timestamp(true, true, false, None, Some(9));
    let prior = share_revocation_timestamp(true, true, true, Some(10), Some(9));
    let retained = share_revocation_timestamp(true, false, false, Some(10), Some(9));
    assert(older is AtCreation && equal is AtObservation && missing is AtCreation && prior is Preserve && retained is Preserve); // checks account_share_redaction_timestamp_rule with the_last_recipient_cannot_revoke_before_creation in store::account_erasure::references::tests::redaction_of_the_last_recipient_preserves_the_creation_bound
}

}
