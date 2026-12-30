use cma_core_store::workspace_worker_store::query_rules::{
    due_lease, due_order, numbered_lease, numbered_write, orphan_lease, LeaseExpiry,
};
use cma_core_store::workspace_worker_store::{lease_fences, LeaseFences};
use vstd::prelude::*;

verus! {

pub fn check_workspace_lease_fences() {
    let first = lease_fences(1);
    let zero = lease_fences(0);
    let maximum = lease_fences(9_223_372_036_854_775_807);
    let overflow = lease_fences(9_223_372_036_854_775_808);
    assert(first == Some(LeaseFences { staged: 1, previous: 0 })); // checks lease_fences_match as workspace_lease_fences with workspace_worker_store_client::check_workspace_lease_fences in workspace_worker_store::workspace_lease_fence_uses_the_exact_signed_predecessor
    assert(zero == Some(LeaseFences { staged: 0, previous: (-1int) as i64 }));
    assert(maximum == Some(LeaseFences { staged: i64::MAX, previous: 9_223_372_036_854_775_806 }));
    assert(overflow.is_none());
}


pub fn check_due_workspace_lease(shards: Vec<i32>, sampled: &str) {
    let query = due_lease(7, shards, sampled);
    let ghost lease = query.lease_options@;
    assert(lease[0] matches LeaseExpiry::Unleased(field) && field@ == "work_lease_expires_at"@); // checks due_workspace_lease_rule with workspace_worker_store_client::check_due_workspace_lease in workspace_worker_store::workspace_discovery_keeps_the_exact_due_and_first_preparation_filter
    assert(lease[1] matches LeaseExpiry::Expired(field, comparison, through)
        && field@ == "work_lease_expires_at"@ && comparison@ == "$lte"@ && through@ == sampled@);
    assert(query.pending && !query.orphan_operation_exists && query.orphan_next_fence == 1 && query.orphan_attempts == 0);
    assert(query.ready_through@ == sampled@);
    assert(query.cutoff_comparison@ == "$lte"@);
    assert(query.preparation.1@ == "create_workspace"@ && query.removal.1@ == "remove_workspace"@);
}

pub fn check_due_workspace_order() {
    let bounded = due_order(9);
    let zero = due_order(0);
    assert(bounded.limit == 9 && bounded.first.0@ == "work_ready_at"@ && bounded.second.0@ == "_id"@); // checks due_workspace_order_rule with workspace_worker_store_client::check_due_workspace_order in workspace_worker_store::workspace_due_query_order_is_ready_then_id_with_the_exact_limit
    assert(bounded.first.1 == 1 && bounded.second.1 == 1 && zero.limit == 0);
}

pub fn check_orphan_workspace_lease(workspace: &str) {
    let exact = orphan_lease(workspace, 19);
    let stale = orphan_lease(workspace, 18);
    assert(exact.id@ == workspace@ && exact.revision == 19 && stale.revision == 18); // checks orphan_workspace_lease_rule with workspace_worker_store_client::check_orphan_workspace_lease in workspace_worker_store::workspace_orphan_lease_lookup_binds_the_exact_revision
    assert(exact.projection.0@ == "op_lease"@ && exact.projection.1 == 1);
}

pub fn check_numbered_workspace_lease() {
    let exact = numbered_lease(9u8, 17u8, LeaseFences { staged: 12, previous: 11 });
    let earlier = numbered_lease(9u8, 17u8, LeaseFences { staged: 11, previous: 10 });
    assert(exact.id == 9 && exact.binding == 17 && exact.previous == 11 && earlier.previous == 10); // checks numbered_workspace_lease_rule with workspace_worker_store_client::check_numbered_workspace_lease in workspace_worker_store::workspace_numbered_lease_projection_binds_the_prior_fence_and_server_time
    assert(exact.clock@ == "$$NOW"@ && exact.conjunction@ == "$and"@ && exact.comparison@ == "$eq"@);
}

pub fn check_numbered_workspace_write(expiry: &str) {
    let update = numbered_write(75u8, 8, 2, expiry);
    assert(update.operation == 75 && (update.work_fence, update.originating_fence) == (8, 2)); // checks numbered_workspace_write_rule with workspace_worker_store_client::check_numbered_workspace_write in workspace_worker_store::workspace_numbered_lease_update_keeps_the_binding_and_expiry_mirrors
    assert(update.omit_from_claim@ == "lease_until_ms"@);
    assert(update.work_expiry@ == expiry@ && update.record_expiry@ == expiry@);
}

}
