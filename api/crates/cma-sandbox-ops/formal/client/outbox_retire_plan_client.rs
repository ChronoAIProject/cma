use cma_sandbox_ops::outbox_retire_plan_rules::*;
use cma_types::{CompensationDebtKind, OutboxStatus};
use vstd::prelude::*;

verus! {

pub fn check_mint_guard_transfer_route_rule() {
    let recorded = ObservedMintGuard::NeverReserved(Some(RetirementPlanLink {
        operation: "retire:original", fence: 9,
    }));
    let foreign = mint_guard_transfer_route(OutboxStatus::Settled, recorded, false,
        RetirementPlanLink { operation: "retire:other", fence: 9 });
    assert(foreign is Superseded); // checks mint_guard_transfer_route_rule with outbox_retire_plan_client::check_mint_guard_transfer_route_rule in outbox_retire_plan::retirement_plan_admits_only_the_recorded_guard_and_fence
    let historically_unbound = mint_guard_transfer_route(OutboxStatus::Settled,
        ObservedMintGuard::NeverReserved(None), false,
        RetirementPlanLink { operation: "retire:original", fence: 9 });
    assert(historically_unbound is Preserve);
}

pub fn check_fresh_guard_transfer_rule() {
    let stale = fresh_guard_transfer(false, true, 7, 9);
    assert(stale is Superseded); // checks fresh_guard_transfer_rule with outbox_retire_plan_client::check_fresh_guard_transfer_rule in outbox_retire_plan::retirement_plan_admits_only_the_recorded_guard_and_fence
    let immediate = fresh_guard_transfer(false, true, 7, 8);
    assert(immediate is Transfer);
    let preempted = fresh_guard_transfer(true, true, 7, 8);
    assert(preempted is FallBack);
}

pub fn check_retirement_target_route_rule() {
    let old = RetirementMintTarget { operation: "mint", provider: "issuer", digest: "old" };
    let new = RetirementMintTarget { operation: "mint", provider: "issuer", digest: "new" };
    let conflict = retirement_target_route("mint", Some(old), Some(new));
    assert(conflict is Conflict); // checks retirement_target_route_rule with outbox_retire_plan_client::check_retirement_target_route_rule in outbox_retire_plan::retirement_plan_admits_only_the_recorded_guard_and_fence
    let key = retirement_target_route("mint", Some(old), None);
    assert(key is Preserve);
}

pub fn check_pending_retirement_plan_rule() {
    let empty = pending_retirement_plan(0, false, false, false);
    assert(empty is Empty); // checks pending_retirement_plan_rule with outbox_retire_plan_client::check_pending_retirement_plan_rule in outbox_retire_plan::retirement_plan_admits_only_the_recorded_guard_and_fence
    let sealed = pending_retirement_plan(0, true, false, false);
    assert(sealed is FallBack);
}

pub fn check_retirement_parent_scope_rule() {
    let origin = RetirementOriginIdentity { kind: RetirementResourceKind::Workspace, resource: "workspace", sandbox: "sand", owner: "owner" };
    let invalid = retirement_parent_scope(origin, Some("foreign"));
    assert(invalid is InvalidResource); // checks retirement_parent_scope_rule with outbox_retire_plan_client::check_retirement_parent_scope_rule in outbox_retire_plan::retirement_plan_admits_only_the_recorded_guard_and_fence
    let origin = RetirementOriginIdentity { kind: RetirementResourceKind::Sandbox, resource: "sand", sandbox: "sand", owner: "owner" };
    let current = retirement_parent_scope(origin, Some("sand"));
    assert(current is Current);
}

pub fn check_retirement_guard_lineage_rule() {
    let source = RetirementOriginIdentity { kind: RetirementResourceKind::Sandbox, resource: "sand", sandbox: "sand", owner: "owner" };
    let foreign = RetirementOriginIdentity { kind: RetirementResourceKind::Sandbox, resource: "sand", sandbox: "sand", owner: "foreign" };
    let refused = retirement_guard_lineage(source, foreign, 6, 7, Some(true));
    assert(!refused); // checks retirement_guard_lineage_rule with outbox_retire_plan_client::check_retirement_guard_lineage_rule in outbox_retire_plan::retirement_plan_admits_only_the_recorded_guard_and_fence
    let exact = retirement_guard_lineage(source, source, 6, 7, Some(true));
    assert(exact);
}

pub fn check_retirement_seal_selection_rule() {
    let (used, remaining) = retirement_seal_selection(CompensationDebtKind::ChannelUnbind, Some(9u64));
    assert(used is None && remaining == Some(9u64)); // checks retirement_seal_selection_rule with outbox_retire_plan_client::check_retirement_seal_selection_rule in outbox_retire_plan::retirement_plan_admits_only_the_recorded_guard_and_fence
    let (selected, unused) = retirement_seal_selection(CompensationDebtKind::CredentialRevoke, Some(9u64));
    assert(selected == Some(9u64) && unused is None);
}

pub fn check_retirement_key_conflict_rule() {
    let duplicate = retirement_key_conflict(false, true);
    assert(duplicate); // checks retirement_key_conflict_rule with outbox_retire_plan_client::check_retirement_key_conflict_rule in outbox_retire_plan::retirement_plan_admits_only_the_recorded_guard_and_fence
    let fresh = retirement_key_conflict(false, false);
    assert(!fresh);
}

pub fn check_retirement_successor_write_rule() {
    let different = retirement_successor_write(Some(false));
    assert(different is Conflict); // checks retirement_successor_write_rule with outbox_retire_plan_client::check_retirement_successor_write_rule in outbox_retire_plan::retirement_plan_admits_only_the_recorded_guard_and_fence
    let missing = retirement_successor_write(None);
    assert(missing is Write);
}

pub fn check_retire_guard_insert_rule() {
    let no_targets = retire_guard_insert(0, true);
    assert(no_targets is None); // checks retire_guard_insert_rule with outbox_retire_plan_client::check_retire_guard_insert_rule in outbox_retire_plan::retirement_plan_admits_only_the_recorded_guard_and_fence
    let ready = retire_guard_insert(1, false);
    assert(ready is Insert);
}

pub fn check_retirement_guard_write_order_rule() {
    let write = retirement_guard_write_order(None, Some(17u64), Some(23u64));
    assert(write@ =~= seq![17u64, 23u64]); // checks retirement_guard_write_order_rule with outbox_retire_plan_client::check_retirement_guard_write_order_rule in outbox_retire_plan::retirement_plan_admits_only_the_recorded_guard_and_fence
    let linked = retirement_guard_write_order(Some(11u64), Some(17u64), None);
    assert(linked@ =~= seq![11u64, 17u64]);
}

pub fn check_retirement_prefetched_guard_rule() {
    let exact = retirement_prefetched_guard(Some(17u64), Some(23u64), Some(29u64));
    assert(exact == Some((17u64, 23u64, 29u64))); // checks retirement_prefetched_guard_rule with outbox_retire_plan_client::check_retirement_prefetched_guard_rule in outbox_retire_plan::retirement_plan_admits_only_the_recorded_guard_and_fence
    let missing = retirement_prefetched_guard(Some(17u64), None::<u64>, Some(29u64));
    assert(missing is None);
}

pub fn check_retirement_finished_batch_rule() {
    let unused = retirement_finished_batch(true, vec![17u64]);
    assert(unused is None); // checks retirement_finished_batch_rule with outbox_retire_plan_client::check_retirement_finished_batch_rule in outbox_retire_plan::retirement_plan_admits_only_the_recorded_guard_and_fence
    let consumed = retirement_finished_batch(false, vec![17u64]);
    assert(consumed matches Some(batch) && batch@ =~= seq![17u64]);
}

}
