use cma_sandbox_domain::turn_timeout::approval::resolution::ApprovalResolution;
use cma_sandbox_domain::turn_timeout::approval::waits::*;
use cma_sandbox_domain::turn_timeout::state::TurnTimeoutError;
use vstd::prelude::*;

verus! {

pub fn check_binding(operations: &[ApprovalOperation], binding: &ApprovalOperationBinding, other: &ApprovalOperationBinding) {
    let itself = same_approval_binding(binding, binding);
    let same = same_approval_binding(binding, other);
    assert(itself && (same ==> binding.operation_id@ == other.operation_id@ && binding.model_attempt_id@ == other.model_attempt_id@ && binding.authority_digest@ == other.authority_digest@)); // checks same_binding_rule with approval_waits_client::check_binding in turn_timeout::receipts_bind_shorten_and_end_one_wait
    let index = bound_operation(operations, binding);
    assert(index is Ok ==> index->Ok_0 < operations@.len() && operations@[index->Ok_0 as int].binding.operation_id@ == binding.operation_id@); // checks bound_operation_rule with approval_waits_client::check_binding in turn_timeout::receipts_bind_shorten_and_end_one_wait
}

pub fn check_budget(clock: BudgetClock, operations: &[ApprovalOperation], operation: &ApprovalOperation) {
    let valid = approval_operation_valid(operation, clock);
    assert(valid && operation.resolution is Some ==> operation.started_at_ms is Some && operation.started_at_ms->0 <= operation.ended_at_ms->0 && operation.ended_at_ms->0 <= clock.observed_at_ms && operation.revision > 0); // checks approval_operation_rule with approval_waits_client::check_budget in turn_timeout::retained_operations_need_one_complete_ordered_receipt
    let budget = approval_budget_valid(clock, operations);
    assert(budget ==> operations@.len() <= 64 && clock.episode_ms <= 300_000 && clock.total_ms > 0 && clock.offset_min_ms <= clock.offset_max_ms && (operations@.len() > 1 ==> operations@[0].binding.operation_id@ != operations@[1].binding.operation_id@)); // checks approval_budget_rule with approval_waits_client::check_budget in turn_timeout::retained_operations_need_one_complete_ordered_receipt
}

pub fn check_registration(operations: &[ApprovalOperation], binding: ApprovalOperationBinding, clock: BudgetClock, deadline: i64, now: i64) {
    let step = registration(operations, &binding, clock, Some(deadline), now);
    assert(match step { Registration::Append { registered_at_ms } => operations@.len() < 64 && registered_at_ms < deadline && registered_at_ms >= now && registered_at_ms <= clock.valid_until_ms, _ => true }); // checks registration_rule with approval_waits_client::check_registration in turn_timeout::receipts_bind_shorten_and_end_one_wait
    let operation = registered_operation(binding, now);
    assert(operation.binding == binding && operation.registered_at_ms == now && operation.revision == 0 && operation.started_at_ms is None && operation.resolution is None); // checks registered_operation_rule with approval_waits_client::check_registration in turn_timeout::receipts_bind_shorten_and_end_one_wait
}

pub fn check_receipts(operation: &ApprovalOperation, pending: PendingReceipt<'_>, resolved: ResolutionReceipt<'_>, clock: BudgetClock, now: i64) {
    let replayed = repeats_receipt(operation, pending.revision, pending.sha256);
    assert(replayed ==> operation.revision == pending.revision && operation.receipt_sha256 is Some); // checks receipt_replay_rule with approval_waits_client::check_receipts in turn_timeout::receipts_bind_shorten_and_end_one_wait
    let time = service_time(pending.created_at_ms, clock.offset_min_ms);
    assert(time is Ok ==> time->Ok_0 == pending.created_at_ms + clock.offset_min_ms); // checks service_time_rule with approval_waits_client::check_receipts in turn_timeout::receipts_bind_shorten_and_end_one_wait
    let wait = pending_effect(operation, pending, clock, now);
    assert(match wait { Ok(PendingEffect::Record { started_at_ms, expires_at_ms, .. }) => operation.resolution is None && pending.revision > operation.revision && started_at_ms >= operation.registered_at_ms && (operation.expires_at_ms is Some ==> expires_at_ms <= operation.expires_at_ms->0), _ => true }); // checks pending_effect_rule with approval_waits_client::check_receipts in turn_timeout::receipts_bind_shorten_and_end_one_wait
    let end = resolution_effect(operation, resolved, clock, now);
    assert(match end { Ok(ResolutionEffect::Record { observed_at_ms, ended_at_ms }) => operation.resolution is None && ended_at_ms >= operation.started_at_ms->0 && ended_at_ms <= observed_at_ms && (resolved.resolution is Approved && operation.expires_at_ms is Some ==> ended_at_ms <= operation.expires_at_ms->0), _ => true }); // checks resolution_effect_rule with approval_waits_client::check_receipts in turn_timeout::receipts_bind_shorten_and_end_one_wait
}

pub fn check_records(waiting: ApprovalOperation, ended: ApprovalOperation, first: String, second: String, review: String, at: i64) {
    let ghost before = (waiting, ended);
    let next = with_recorded_wait(waiting, 3, first, review, at, at);
    assert(next.revision == 3 && next.binding == before.0.binding && next.review_id == Some(review) && next.started_at_ms == Some(at) && next.resolution == before.0.resolution); // checks recorded_wait_rule with approval_waits_client::check_records in turn_timeout::receipts_bind_shorten_and_end_one_wait
    let next = with_recorded_resolution(ended, 4, second, at, ApprovalResolution::Denied);
    assert(next.revision == 4 && next.binding == before.1.binding && next.started_at_ms == before.1.started_at_ms && next.ended_at_ms == Some(at) && next.resolution == Some(ApprovalResolution::Denied)); // checks recorded_resolution_rule with approval_waits_client::check_records in turn_timeout::receipts_bind_shorten_and_end_one_wait
}

pub fn check_waits(operations: &[ApprovalOperation], index: usize, from: i64) {
    let since = open_wait_since(operations);
    let waiting = has_open_wait(operations);
    if index < operations.len() && operations[index].started_at_ms.is_some() && operations[index].resolution.is_none() {
        assert(open_wait(operations@[index as int]));
        assert(since is Some && since->0 <= operations@[index as int].started_at_ms->0); // checks open_wait_rule with approval_waits_client::check_waits in turn_timeout::waits_are_counted_once_and_set_the_earliest_deadline
        assert(waiting); // checks waiting_rule with approval_waits_client::check_waits in turn_timeout::waits_are_counted_once_and_set_the_earliest_deadline
    }
    let next = next_wait(operations, from);
    assert(next is Some ==> from <= (next->0).0 && (next->0).0 < (next->0).1 && waited_at(operations@, (next->0).0 as int)); // checks next_wait_rule with approval_waits_client::check_waits in turn_timeout::waits_are_counted_once_and_set_the_earliest_deadline
}

pub fn check_budget_use(operations: &[ApprovalOperation], total: i64) {
    let exhausted = budget_exhaustion_ms(operations, total);
    if let Some(time) = exhausted {
        let used = consumed_wait_ms(operations, time, time);
        assert(total > 0 ==> used == total); // checks budget_exhaustion_rule with approval_waits_client::check_budget_use in turn_timeout::waits_are_counted_once_and_set_the_earliest_deadline
    }
    let nothing = consumed_wait_ms(operations, i64::MIN, i64::MIN);
    assert(nothing == 0); // checks consumed_wait_rule with approval_waits_client::check_budget_use in turn_timeout::waits_are_counted_once_and_set_the_earliest_deadline
}

pub fn check_deadline(operations: &[ApprovalOperation], index: usize, episode: i64, exhausted: i64) {
    let deadline = approval_deadline_ms(operations, episode, Some(exhausted));
    let end = episode_end_ms(1_000, Some(1_500), 700);
    let short = episode_end_ms(1_000, Some(1_500), 200);
    assert(end == 1_500 && short == 1_200); // checks episode_end_rule with approval_waits_client::check_deadline in turn_timeout::waits_are_counted_once_and_set_the_earliest_deadline
    if index < operations.len() && operations[index].started_at_ms.is_some() && operations[index].ended_at_ms.is_none() {
        assert(episode_due(operations@[index as int], episode));
        assert(deadline is Some && deadline->0 <= exhausted && deadline->0 <= episode_end(operations@[index as int].started_at_ms->0, operations@[index as int].expires_at_ms, episode)); // checks approval_deadline_rule with approval_waits_client::check_deadline in turn_timeout::waits_are_counted_once_and_set_the_earliest_deadline
    }
    let time = later(3, 5);
    let back = later(5, 3);
    assert(time == 5 && back == 5); // checks later_wait_time_rule with approval_waits_client::check_deadline in turn_timeout::waits_are_counted_once_and_set_the_earliest_deadline
}

}
