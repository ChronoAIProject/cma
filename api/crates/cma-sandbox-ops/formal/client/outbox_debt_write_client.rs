use cma_sandbox_ops::outbox_debt_write_rules::*;
use cma_sandbox_ops::outbox_retire_plan_rules::RetirementResourceKind;
use cma_types::OutboxStatus;
use vstd::prelude::*;

verus! {
pub fn check_debt_lease_text_rule(stored: &str) {
    let allowed = [stored, "active"];
    let listed = debt_lease_text(&allowed, stored);
    proof { assert(allowed@[0]@ == stored@); }
    assert(listed);
    let none: [&str; 0] = [];
    let empty = debt_lease_text(&none, stored);
    let other = ["active"];
    let refused = debt_lease_text(&other, "failed");
    proof {
        reveal_strlit("failed");
        reveal_strlit("active");
        assert("failed"@[0] != "active"@[0]);
    }
    assert(!refused && !empty); // checks debt_lease_text_rule with outbox_debt_write_client::check_debt_lease_text_rule in outbox_debt_write::debt_lease_text_rule
}
pub fn check_debt_parent_read_rule(stored: Option<&str>, sandbox: &str) {
    let own = debt_parent_read(RetirementResourceKind::Sandbox, stored, sandbox);
    assert(own is Itself);
    let named = debt_parent_read(RetirementResourceKind::Agent, Some(sandbox), sandbox);
    assert(named is Sandbox);
    let foreign = debt_parent_read(RetirementResourceKind::Workspace, None, sandbox);
    assert(foreign is Foreign); // checks debt_parent_read_rule with outbox_debt_write_client::check_debt_parent_read_rule in outbox_debt_write::debt_parent_read_rule
}
pub fn check_debt_row_lookup_rule() {
    let unknown = debt_row_lookup(None);
    let listed = debt_row_lookup(Some(true));
    assert(unknown && listed);
    let absent = debt_row_lookup(Some(false));
    assert(!absent); // checks debt_row_lookup_rule with outbox_debt_write_client::check_debt_row_lookup_rule in outbox_debt_write::debt_row_lookup_rule
}
pub fn check_guard_debt_stands_rule() {
    let inserted = guard_debt_stands(None);
    let open = guard_debt_stands(Some(OutboxStatus::GuardPending));
    assert(inserted && open);
    let settled = guard_debt_stands(Some(OutboxStatus::Settled));
    assert(!settled); // checks guard_debt_stands_rule with outbox_debt_write_client::check_guard_debt_stands_rule in outbox_debt_write::guard_debt_stands_rule
}
pub fn check_payable_debt_stands_rule() {
    let inserted = payable_debt_stands(None);
    let dead = payable_debt_stands(Some(OutboxStatus::DeadLetter));
    assert(inserted && dead);
    let guard = payable_debt_stands(Some(OutboxStatus::GuardPending));
    assert(!guard); // checks payable_debt_stands_rule with outbox_debt_write_client::check_payable_debt_stands_rule in outbox_debt_write::payable_debt_stands_rule
}
pub fn check_guard_resolution_write_rule(due_at_ms: i64, current: OutboxStatus) {
    let first = guard_resolution_write(None, OutboxStatus::GuardPending, Some(due_at_ms));
    assert((first matches GuardResolutionWrite::Write(next) && next is Pending));
    let cleared = guard_resolution_write(None, OutboxStatus::GuardPending, None);
    assert((cleared matches GuardResolutionWrite::Write(next) && next is Settled));
    let kept = guard_resolution_write(Some(true), OutboxStatus::DeadLetter, Some(due_at_ms));
    assert(kept is Kept);
    let different = guard_resolution_write(Some(false), current, None);
    assert(different is Superseded); // checks guard_resolution_write_rule with outbox_debt_write_client::check_guard_resolution_write_rule in outbox_debt_write::guard_resolution_write_rule
}
pub fn check_mint_dispatch_rule(recorded: Option<bool>) {
    let fresh = mint_dispatch(OutboxStatus::GuardPending, None);
    let same = mint_dispatch(OutboxStatus::GuardPending, Some(true));
    let other = mint_dispatch(OutboxStatus::GuardPending, Some(false));
    assert(fresh is Reserve && same is Existing && other is Conflict);
    let closed = mint_dispatch(OutboxStatus::Settled, recorded);
    assert(closed is Superseded); // checks mint_dispatch_rule with outbox_debt_write_client::check_mint_dispatch_rule in outbox_debt_write::mint_dispatch_rule
}
pub fn check_dispatch_time_left_rule() {
    let odd = dispatch_time_left(7);
    let none = dispatch_time_left(-4);
    assert(none == 0);
    let half = dispatch_time_left(5_000);
    assert(half == 2_500 && odd == 3); // checks dispatch_time_left_rule with outbox_debt_write_client::check_dispatch_time_left_rule in outbox_debt_write::dispatch_time_left_rule
}
pub fn check_mint_clears_guard_rule() {
    let exact = mint_clears_guard(Some(true));
    assert(exact);
    let other = mint_clears_guard(Some(false));
    let none = mint_clears_guard(None);
    assert(!other && !none); // checks mint_clears_guard_rule with outbox_debt_write_client::check_mint_clears_guard_rule in outbox_debt_write::mint_clears_guard_rule
}
pub fn check_rollback_slot_released_rule() {
    let released = rollback_slot_released(Some(true));
    assert(released);
    let held = rollback_slot_released(Some(false));
    let unknown = rollback_slot_released(None);
    assert(!held && !unknown); // checks rollback_slot_released_rule with outbox_debt_write_client::check_rollback_slot_released_rule in outbox_debt_write::rollback_slot_released_rule
}
pub fn check_rollback_guard_rule(now_ms: i64) {
    let closed = rollback_guard(false, now_ms);
    assert(closed is NeverDispatched);
    let due = rollback_guard(true, now_ms);
    assert(due == RollbackGuard::Activate { due_at_ms: now_ms }); // checks rollback_guard_rule with outbox_debt_write_client::check_rollback_guard_rule in outbox_debt_write::rollback_guard_rule
}
pub fn check_preemption_proof_rule(write_fence: u64, retire_fence: u64) {
    let stored = preemption_proof(true, write_fence, retire_fence);
    assert(stored is Stored);
    let next = preemption_proof(false, 7, 8);
    assert(next is Direct);
    let skipped = preemption_proof(false, 7, 9);
    let last = preemption_proof(false, u64::MAX, retire_fence);
    assert(skipped is Superseded && last is Superseded); // checks preemption_proof_rule with outbox_debt_write_client::check_preemption_proof_rule in outbox_debt_write::preemption_proof_rule
}
pub fn check_guard_handover_rule(mint: u64) {
    let none = guard_handover::<u64>(None);
    assert(none is NeverDispatched);
    let handed = guard_handover(Some(mint));
    assert(handed == GuardHandover::Transfer(mint)); // checks guard_handover_rule with outbox_debt_write_client::check_guard_handover_rule in outbox_debt_write::guard_handover_rule
}
pub fn check_home_allocation_record_rule(owner: &str) {
    let pool = home_allocation_record(owner, owner);
    assert(pool is PreparedHome);
    let customer = home_allocation_record("user", "pool");
    proof {
        reveal_strlit("user");
        reveal_strlit("pool");
        assert("user"@[0] != "pool"@[0]);
    }
    assert(customer is OwnSandbox); // checks home_allocation_record_rule with outbox_debt_write_client::check_home_allocation_record_rule in outbox_debt_write::home_allocation_record_rule
}

pub fn check_debt_batch_rule() {
    let nothing = debt_batch(0, false, true);
    let seal = debt_batch(0, true, true);
    assert(nothing is Empty && seal is EachAlone);
    let several = debt_batch(2, false, true);
    let unlisted = debt_batch(2, false, false);
    let one = debt_batch(1, true, true);
    assert(several is Together && unlisted is EachAlone && one is EachAlone); // checks debt_batch_rule with outbox_debt_write_client::check_debt_batch_rule in outbox_debt_write::debt_batch_rule
}
pub fn check_debt_batch_together_rule() {
    let all = debt_batch_together(DebtBatch::Together, 2, &[false, false]);
    let first = debt_batch_together(DebtBatch::Together, 2, &[true, false]);
    let last = debt_batch_together(DebtBatch::Together, 2, &[false, true]);
    let short = debt_batch_together(DebtBatch::Together, 2, &[false]);
    let single = debt_batch_together(DebtBatch::EachAlone, 2, &[false, false]);
    assert(all && !first && !last && !short && !single); // checks debt_batch_together_rule with outbox_debt_write_client::check_debt_batch_together_rule in outbox_debt_write::debt_batch_together_rule
}
pub fn check_credential_seal_write_rule() {
    let first = credential_seal_write(None);
    let same = credential_seal_write(Some(true));
    let other = credential_seal_write(Some(false));
    assert(first is Write && same is Kept && other is Conflict); // checks credential_seal_write_rule with outbox_debt_write_client::check_credential_seal_write_rule in outbox_debt_write::credential_seal_write_rule
}
}
