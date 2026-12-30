use cma_core_store::agent_access_requests::query_rules::{
    claim_order, claimable, live_lease, replacement, ClaimLease,
};
use vstd::prelude::*;

verus! {

pub fn check_live_lease(request: &str, token: &str, member: &str) {
    let query = live_lease(request, token, member, 125, 7);
    assert(query.id@ == request@ && query.lease_id@ == request@ && query.after == 125 && query.comparison@ == "$gt"@); // checks access_live_lease_query_rule with agent_access_query_client::check_live_lease in agent_access_requests::access_request_lease_filter_retains_the_exact_fence_and_cutoff
    assert(query.token@ == token@ && query.holder@ == member@ && query.schema == 7);
}

pub fn check_claimable(pending_age: &str) {
    let query = claimable(100, pending_age);
    let ghost lease = query.lease_options@;
    assert(lease[0] matches ClaimLease::Missing(field) && field@ == "record.lease"@); // checks access_claimable_query_rule with agent_access_query_client::check_claimable in agent_access_worker::worker_discovery_uses_inclusive_cutoffs_and_stable_order
    assert(lease[1] matches ClaimLease::Expired(field, comparison, sample)
        && field@ == "record.lease.expires_at"@ && comparison@ == "$lte"@ && sample == 100);
    assert(query.cutoff_comparison@ == "$lte"@ && query.retry_through == 100);
    assert(query.pending_through@ == pending_age@ && query.pending@ == "pending"@ && query.pending_comparison@ == "$ne"@);
    assert(query.phases@[0]@ == "pending"@ && query.phases@[7]@ == "notifying"@);
}

pub fn check_claim_order() {
    let order = claim_order();
    assert(order.retry.0@ == "record.retry_at"@ && order.creation.0@ == "record.created_at"@ && order.identity.0@ == "_id"@); // checks access_claim_order_query_rule with agent_access_query_client::check_claim_order in agent_access_worker::worker_discovery_uses_inclusive_cutoffs_and_stable_order
    assert((order.retry.1, order.creation.1, order.identity.1) == (1, 1, 1));
}

pub fn check_replacement(request: &str) {
    let valid = replacement(request, i64::MAX as u64, 7, 9u8);
    let overflow = replacement(request, i64::MAX as u64 + 1, 7, 9u8);
    assert(overflow.is_none() && valid.is_some() && valid.unwrap().revision == i64::MAX && valid.unwrap().lease == 9); // checks access_replacement_query_rule with agent_access_query_client::check_replacement in agent_access_worker::worker_replacements_fence_the_exact_revision_and_live_lease
    assert(valid.unwrap().id@ == request@ && valid.unwrap().schema == 7);
}

}
