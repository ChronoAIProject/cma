use cma_core_store::agent_log_segments::writer_plan::capacity::AppendCapacity;
use cma_core_store::agent_worker_capacity::rules::*;
use cma_sandbox_domain::first_message_shape::FirstMessageDelivery;
use cma_sandbox_domain::lease::{lease_facts, ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

// An Agent at rest. Each statement below changes only the fields that it names.
fn resting<'a>(
    lease: Option<&'a ActiveOpLease>, logs: &'a [CapacityLog<'a>], receipts: &'a [CapacityReceipt<'a>],
    next_receipts: &'a [CapacityReceipt<'a>], debts: &'a [CapacityDebt<'a>],
) -> (p: CapacityPublication<'a>)
    ensures
        p.attempts == 0 && p.next_attempts == 0 && p.status is Ready && p.next_status is Ready && p.lease == lease && p.next_lease == lease,
        p.logs == logs && p.receipts == receipts && p.next_receipts == next_receipts,
        p.preparation.debts == debts && p.preparation.open_operation == Some("open-key"),
        !p.preparation.opened && p.preparation.resolved_skills is None && !p.preparation.lifecycle_origin,
        !p.preparation.warm_conversation && p.preparation.live_skills == 0 && !p.preparation.conversation,
        p.preparation.runtime_generation is None && p.preparation.active_turn is None && !p.preparation.operation,
        p.preparation.queued_messages == 0 && !p.preparation.ready,
        p.requested_stop is None && p.next_requested_stop is None && p.next_failure is None,
        p.next_debts == 0 && !p.next_cleanup_deferred && p.next_last_skill is None && !p.next_work_leased && p.agent == "agent-a" && p.holder == "worker-a" && p.fence == 7,
        p.updated_at == "12:01" && p.appended_at == "12:01" && p.event is Absent,
        p.stop_reason is None && p.stopped_at is None && p.deleted_at is None,
{
    CapacityPublication {
        status: AgentStatus::Ready,
        attempts: 0,
        lease,
        requested_stop: None,
        receipts,
        preparation: CapacityPreparation {
            lifecycle_origin: false,
            warm_conversation: false,
            live_skills: 0,
            conversation: false,
            runtime_generation: None,
            active_turn: None,
            operation: false,
            queued_messages: 0,
            ready: false,
            open_operation: Some("open-key"),
            debts,
            opened: false,
            resolved_skills: None,
        },
        agent: "agent-a",
        next_status: AgentStatus::Ready,
        next_attempts: 0,
        next_lease: lease,
        next_requested_stop: None,
        next_receipts,
        next_failure: None,
        next_debts: 0,
        next_cleanup_deferred: false,
        next_last_skill: None,
        next_work_leased: false,
        updated_at: "12:01",
        stop_reason: None,
        stopped_at: None,
        deleted_at: None,
        holder: "worker-a",
        fence: 7,
        appended_at: "12:01",
        logs,
        event: CapacityEvent::Absent,
    }
}

fn only_the_same_status_agrees() {
    let same = same_status(AgentStatus::Stopping, AgentStatus::Stopping);
    let near = same_status(AgentStatus::Stopping, AgentStatus::Stopped);
    let far = same_status(AgentStatus::Deleting, AgentStatus::Deleted);
    assert(same && !near && !far); // checks capacity_same_status_rule with agent_worker_capacity_client::only_the_same_status_agrees in agent_worker_capacity::terminal_events_name_this_agent_and_transition
}

fn only_the_same_effect_agrees() {
    let same = same_effect(CapacityEffect::RemoveHome, CapacityEffect::RemoveHome);
    let other = same_effect(CapacityEffect::RemoveHome, CapacityEffect::RemoveWorktree);
    assert(same && !other); // checks capacity_same_effect_rule with agent_worker_capacity_client::only_the_same_effect_agrees in agent_worker_capacity::a_cleanup_step_adds_one_new_receipt
}

fn events_name_this_agent_and_transition() {
    let rest = resting(None, &[], &[], &[], &[]);
    let absent = transition_event(&rest, AgentStatus::Failed);
    let exact = transition_event(&CapacityPublication {
        event: CapacityEvent::StatusChanged { agent: "agent-a", from: AgentStatus::Ready, to: AgentStatus::Failed }, ..rest
    }, AgentStatus::Failed);
    let foreign = transition_event(&CapacityPublication {
        event: CapacityEvent::StatusChanged { agent: "agent-b", from: AgentStatus::Ready, to: AgentStatus::Failed }, ..rest
    }, AgentStatus::Failed);
    let stale = transition_event(&CapacityPublication {
        event: CapacityEvent::StatusChanged { agent: "agent-a", from: AgentStatus::Working, to: AgentStatus::Failed }, ..rest
    }, AgentStatus::Failed);
    let deleted = transition_event(&CapacityPublication {
        event: CapacityEvent::Deleted { agent: "agent-a" }, ..rest
    }, AgentStatus::Failed);
    assert(absent && exact && !foreign && !stale && !deleted); // checks capacity_transition_event_rule with agent_worker_capacity_client::events_name_this_agent_and_transition in agent_worker_capacity::terminal_events_name_this_agent_and_transition
}

fn the_fence_belongs_to_the_named_operation(stop: &ActiveOpLease)
    requires lease_facts(stop).1 is StopAgent, lease_facts(stop).2 == 7,
{
    let rest = resting(Some(stop), &[], &[], &[], &[]);
    let held = holds_operation(&rest, true);
    let as_delete = holds_operation(&rest, false);
    let later = holds_operation(&CapacityPublication { fence: 8, ..rest }, true);
    let none = holds_operation(&CapacityPublication { lease: None, ..rest }, true);
    assert(held && !as_delete && !later && !none); // checks capacity_operation_fence_rule with agent_worker_capacity_client::the_fence_belongs_to_the_named_operation in agent_worker_capacity::stop_completion_uses_its_reserve_under_its_own_fence
}

fn a_stop_needs_its_reason_time_and_fence(stop: &ActiveOpLease)
    requires lease_facts(stop).1 is StopAgent, lease_facts(stop).2 == 7,
{
    let undelivered = CapacityLog::FirstMessageChanged { state: FirstMessageDelivery::Failed };
    let delivered = CapacityLog::FirstMessageChanged { state: FirstMessageDelivery::Completed };
    let logs = [CapacityLog::TurnInterrupted, undelivered, CapacityLog::Stopped { reason: "owner" }];
    let swapped = [undelivered, CapacityLog::TurnInterrupted, CapacityLog::Stopped { reason: "owner" }];
    let completed = [CapacityLog::TurnInterrupted, delivered, CapacityLog::Stopped { reason: "owner" }];
    let rest = resting(Some(stop), &logs, &[], &[], &[]);
    let stopped = CapacityPublication {
        status: AgentStatus::Stopping, next_status: AgentStatus::Stopped, stop_reason: Some("owner"),
        stopped_at: Some("12:01"), ..rest
    };
    let exact = stop_evidence(&stopped);
    let order = stop_evidence(&CapacityPublication { logs: &swapped, ..stopped });
    let message = stop_evidence(&CapacityPublication { logs: &completed, ..stopped });
    let reason = stop_evidence(&CapacityPublication { stop_reason: Some("failed"), ..stopped });
    let time = stop_evidence(&CapacityPublication { stopped_at: Some("12:00"), ..stopped });
    let fence = stop_evidence(&CapacityPublication { fence: 6, ..stopped });
    let pending = stop_evidence(&CapacityPublication { next_requested_stop: Some("owner"), ..stopped });
    assert(exact && !order && !message && !reason && !time && !fence && !pending); // checks capacity_stop_evidence_rule with agent_worker_capacity_client::a_stop_needs_its_reason_time_and_fence in agent_worker_capacity::stop_completion_uses_its_reserve_under_its_own_fence
}

fn a_delete_needs_its_marker_time_and_agent(delete: &ActiveOpLease)
    requires lease_facts(delete).1 is DeleteAgent, lease_facts(delete).2 == 7,
{
    let logs = [CapacityLog::Deleted];
    let twice = [CapacityLog::Deleted, CapacityLog::Deleted];
    let rest = resting(Some(delete), &logs, &[], &[], &[]);
    let deleted = CapacityPublication {
        status: AgentStatus::Deleting, next_status: AgentStatus::Deleted, deleted_at: Some("12:01"),
        event: CapacityEvent::Deleted { agent: "agent-a" }, ..rest
    };
    let exact = delete_evidence(&deleted);
    let silent = delete_evidence(&CapacityPublication { event: CapacityEvent::Absent, ..deleted });
    let foreign = delete_evidence(&CapacityPublication { event: CapacityEvent::Deleted { agent: "agent-b" }, ..deleted });
    let duplicate = delete_evidence(&CapacityPublication { logs: &twice, ..deleted });
    let fence = delete_evidence(&CapacityPublication { fence: 8, ..deleted });
    let undated = delete_evidence(&CapacityPublication { deleted_at: None, ..deleted });
    assert(exact && silent && !foreign && !duplicate && !fence && !undated); // checks capacity_delete_evidence_rule with agent_worker_capacity_client::a_delete_needs_its_marker_time_and_agent in agent_worker_capacity::delete_completion_uses_the_delete_reserve
}

fn an_open_intent_needs_its_own_debt(start: &ActiveOpLease, request: &[u8])
    requires
        lease_facts(start).1 is StartAgent, lease_facts(start).7 is Executing,
        request@.len() == 64, forall |i: int| 0 <= i < 64 ==> request@[i] == 97,
{
    let own = [
        CapacityDebt { effect: CapacityEffect::MaterializeHome, operation: "open-key", request },
        CapacityDebt { effect: CapacityEffect::OpenConversation, operation: "open-key", request },
    ];
    let foreign = [CapacityDebt { effect: CapacityEffect::OpenConversation, operation: "other-key", request }];
    let short = [CapacityDebt { effect: CapacityEffect::OpenConversation, operation: "open-key", request: &[97u8] }];
    let rest = resting(Some(start), &[], &[], &[], &own);
    proof { assert(capacity_open_debt(rest.preparation.debts@[1], "open-key"@)); }
    let exact = open_intent(&rest);
    let other = open_intent(&CapacityPublication {
        preparation: CapacityPreparation { debts: &foreign, ..rest.preparation }, ..rest });
    let digest = open_intent(&CapacityPublication {
        preparation: CapacityPreparation { debts: &short, ..rest.preparation }, ..rest });
    let settled = open_intent(&CapacityPublication { lease: None, ..rest });
    assert(exact && !other && !digest && !settled); // checks capacity_open_intent_rule with agent_worker_capacity_client::an_open_intent_needs_its_own_debt in agent_worker_capacity::startup_failure_names_only_the_reached_step
}

fn a_recorded_effect_is_found_anywhere() {
    let first = CapacityReceipt { effect: CapacityEffect::AddWorktree, operation: "a", request: "b", completed_at: "12:00" };
    let receipts = [first, CapacityReceipt { effect: CapacityEffect::CloseProcess, ..first }];
    proof { assert(receipts@[1].effect is CloseProcess); }
    let last = effect_recorded(&receipts, CapacityEffect::CloseProcess);
    let absent = effect_recorded(&receipts, CapacityEffect::RemoveHome);
    let empty = effect_recorded(&[], CapacityEffect::CloseProcess);
    assert(last && !absent && !empty); // checks capacity_effect_recorded_rule with agent_worker_capacity_client::a_recorded_effect_is_found_anywhere in agent_worker_capacity::a_cleanup_step_adds_one_new_receipt
}

fn a_startup_reports_only_its_reached_step() {
    let done = [CapacityReceipt { effect: CapacityEffect::AddWorktree, operation: "a", request: "b", completed_at: "12:00" }];
    let rest = resting(None, &[], &done, &done, &[]);
    let starting = CapacityPublication { status: AgentStatus::Starting, ..rest };
    let opened = CapacityPublication { preparation: CapacityPreparation { opened: true, ..rest.preparation }, ..starting };
    proof { assert(done@[0].effect is AddWorktree); }
    let home = preparation_stage(&starting, CapacityStage::MaterializeHome);
    let worktree = preparation_stage(&starting, CapacityStage::AddWorktree);
    let publish = preparation_stage(&opened, CapacityStage::PublishReady);
    let late = preparation_stage(&opened, CapacityStage::MaterializeHome);
    let live = preparation_stage(&rest, CapacityStage::MaterializeHome);
    let skill = preparation_stage(&CapacityPublication {
        preparation: CapacityPreparation { resolved_skills: Some(0), ..rest.preparation }, ..starting }, CapacityStage::InstallSkill);
    let fresh = resting(None, &[], &[], &[], &[]);
    let waiting = CapacityPublication {
        status: AgentStatus::Starting, preparation: CapacityPreparation { lifecycle_origin: true, ..fresh.preparation }, ..fresh };
    let wait = preparation_stage(&waiting, CapacityStage::WaitForWorkspace);
    let touched = preparation_stage(&CapacityPublication { receipts: &done, ..waiting }, CapacityStage::WaitForWorkspace);
    assert(home && !worktree && publish && !late && !live && !skill && wait && !touched); // checks capacity_preparation_stage_rule with agent_worker_capacity_client::a_startup_reports_only_its_reached_step in agent_worker_capacity::startup_failure_names_only_the_reached_step
}

fn only_the_owning_operation_reports_a_failure() {
    let failure = CapacityFailure { class: "full", detail: "limit" };
    let turn = [CapacityLog::CapacityExhausted { failure }];
    let startup = [CapacityLog::PreparationFailed { stage: CapacityStage::MaterializeHome, failure }];
    let rest = resting(None, &turn, &[], &[], &[]);
    let starting = CapacityPublication { status: AgentStatus::Starting, logs: &startup, ..rest };
    let exact = logged_failure(&rest, Some(MajorOpKind::Turn));
    let other = logged_failure(&rest, Some(MajorOpKind::StartAgent));
    let settled = logged_failure(&rest, None);
    let prepared = logged_failure(&starting, Some(MajorOpKind::StartAgent));
    let late = logged_failure(&CapacityPublication { status: AgentStatus::Ready, ..starting }, Some(MajorOpKind::StartAgent));
    assert(exact == Some(failure) && other is None && settled is None && prepared == Some(failure) && late is None); // checks capacity_logged_failure_rule with agent_worker_capacity_client::only_the_owning_operation_reports_a_failure in agent_worker_capacity::a_turn_may_end_on_the_exact_capacity_failure
}

fn the_agent_keeps_both_failure_fields() {
    let failure = CapacityFailure { class: "full", detail: "limit" };
    let logs = [CapacityLog::CapacityExhausted { failure }];
    let rest = resting(None, &logs, &[], &[], &[]);
    let kept = CapacityPublication { next_failure: Some(failure), ..rest };
    proof { assert(capacity_logged_failure_rule(&kept, Some(MajorOpKind::Turn), Some(failure))); }
    let exact = failure_retained(&kept, Some(MajorOpKind::Turn));
    let detail = failure_retained(&CapacityPublication {
        next_failure: Some(CapacityFailure { class: "full", detail: "other" }), ..rest }, Some(MajorOpKind::Turn));
    let missing = failure_retained(&rest, Some(MajorOpKind::Turn));
    assert(exact && !detail && !missing); // checks capacity_failure_retained_rule with agent_worker_capacity_client::the_agent_keeps_both_failure_fields in agent_worker_capacity::a_turn_may_end_on_the_exact_capacity_failure
}

fn a_startup_failure_needs_its_own_operation(start: &ActiveOpLease, turn: &ActiveOpLease)
    requires lease_facts(start).1 is StartAgent, lease_facts(turn).1 is Turn,
{
    let failure = CapacityFailure { class: "refused", detail: "home" };
    let logs = [CapacityLog::PreparationFailed { stage: CapacityStage::MaterializeHome, failure }];
    let rest = resting(Some(start), &logs, &[], &[], &[]);
    let failed = CapacityPublication {
        status: AgentStatus::Starting, next_status: AgentStatus::Failed, next_failure: Some(failure), ..rest
    };
    proof { assert(capacity_logged_failure_rule(&failed, Some(MajorOpKind::StartAgent), Some(failure))); }
    let exact = startup_failure_evidence(&failed);
    let other = startup_failure_evidence(&CapacityPublication { lease: Some(turn), ..failed });
    let late = startup_failure_evidence(&CapacityPublication { updated_at: "12:00", ..failed });
    let running = startup_failure_evidence(&CapacityPublication { status: AgentStatus::Ready, ..failed });
    assert(exact && !other && !late && !running); // checks capacity_startup_failure_rule with agent_worker_capacity_client::a_startup_failure_needs_its_own_operation in agent_worker_capacity::startup_failure_names_only_the_reached_step
}

fn exhaustion_needs_a_live_settled_agent_and_the_exact_class() {
    let failure = CapacityFailure { class: "full", detail: "limit" };
    let logs = [CapacityLog::CapacityExhausted { failure }];
    let rest = resting(None, &logs, &[], &[], &[]);
    let ended = CapacityPublication { next_status: AgentStatus::Failed, next_failure: Some(failure), ..rest };
    proof { assert(capacity_logged_failure_rule(&ended, Some(MajorOpKind::Turn), Some(failure))); }
    let exact = capacity_failure_evidence(&ended, Some(MajorOpKind::Turn), "full");
    let class = capacity_failure_evidence(&ended, Some(MajorOpKind::Turn), "refused");
    let stopping = capacity_failure_evidence(&CapacityPublication { requested_stop: Some("owner"), ..ended }, Some(MajorOpKind::Turn), "full");
    let dead = capacity_failure_evidence(&CapacityPublication { status: AgentStatus::Stopped, ..ended }, Some(MajorOpKind::Turn), "full");
    let busy = capacity_failure_evidence(&CapacityPublication { next_debts: 1, ..ended }, Some(MajorOpKind::Turn), "full");
    let skill = capacity_failure_evidence(&CapacityPublication { next_last_skill: Some(CapacitySkill::Pending), ..ended }, Some(MajorOpKind::Turn), "full");
    let leased = capacity_failure_evidence(&CapacityPublication { next_work_leased: true, ..ended }, Some(MajorOpKind::Turn), "full");
    assert(exact && !class && !stopping && !dead && !busy && !skill && !leased); // checks capacity_exhaustion_rule with agent_worker_capacity_client::exhaustion_needs_a_live_settled_agent_and_the_exact_class in agent_worker_capacity::a_turn_may_end_on_the_exact_capacity_failure
}

fn custody_covers_every_field_holder_and_fence(held: &ActiveOpLease, renewed: &ActiveOpLease)
    requires
        lease_facts(held).2 == 7, lease_facts(held).4 == "worker-a"@,
        lease_facts(renewed).5 > lease_facts(held).5,
{
    let rest = resting(Some(held), &[], &[], &[], &[]);
    let exact = custody_unchanged(&rest);
    let longer = custody_unchanged(&CapacityPublication { next_lease: Some(renewed), ..rest });
    let holder = custody_unchanged(&CapacityPublication { holder: "worker-b", ..rest });
    let fence = custody_unchanged(&CapacityPublication { fence: 8, ..rest });
    let released = custody_unchanged(&CapacityPublication { next_lease: None, ..rest });
    assert(exact && !longer && !holder && !fence && !released); // checks capacity_custody_unchanged_rule with agent_worker_capacity_client::custody_covers_every_field_holder_and_fence in agent_worker_capacity::a_cleanup_step_keeps_its_custody
}

fn one_receipt_follows_the_unchanged_history() {
    let first = CapacityReceipt { effect: CapacityEffect::CloseProcess, operation: "a", request: "b", completed_at: "12:00" };
    let added = CapacityReceipt { effect: CapacityEffect::RemoveHome, operation: "c", request: "d", completed_at: "12:01" };
    let before = [first];
    let after = [first, added];
    let rewritten = [CapacityReceipt { request: "x", ..first }, added];
    let exact = added_receipt(&before, &after);
    let changed = added_receipt(&before, &rewritten);
    let same = added_receipt(&before, &before);
    let two = added_receipt(&[], &after);
    proof { assert(!capacity_same_receipt(before@[0], rewritten@[0])); }
    assert(exact == Some(added) && changed is None && same is None && two is None); // checks capacity_added_receipt_rule with agent_worker_capacity_client::one_receipt_follows_the_unchanged_history in agent_worker_capacity::a_cleanup_step_adds_one_new_receipt
}

fn a_cleanup_step_uses_its_own_reserve(stop: &ActiveOpLease, delete: &ActiveOpLease)
    requires
        lease_facts(stop).1 is StopAgent, lease_facts(stop).2 == 7, lease_facts(stop).4 == "worker-a"@,
        lease_facts(delete).1 is DeleteAgent, lease_facts(delete).2 == 7, lease_facts(delete).4 == "worker-a"@,
{
    let closed = [CapacityReceipt { effect: CapacityEffect::CloseProcess, operation: "a", request: "b", completed_at: "12:01" }];
    let removed = [CapacityReceipt { effect: CapacityEffect::RemoveHome, operation: "a", request: "b", completed_at: "12:01" }];
    let noise = [CapacityLog::Other];
    let rest = resting(Some(stop), &[], &[], &closed, &[]);
    let stopping = CapacityPublication {
        status: AgentStatus::Stopping, next_status: AgentStatus::Stopping,
        requested_stop: Some("owner"), next_requested_stop: Some("owner"), ..rest
    };
    let deleting = CapacityPublication {
        status: AgentStatus::Deleting, next_status: AgentStatus::Deleting, lease: Some(delete), next_lease: Some(delete), ..rest
    };
    let close = cleanup_step(&stopping);
    let home = cleanup_step(&CapacityPublication { next_receipts: &removed, ..deleting });
    let stop_home = cleanup_step(&CapacityPublication { next_receipts: &removed, ..stopping });
    let logged = cleanup_step(&CapacityPublication { logs: &noise, ..stopping });
    let withdrawn = cleanup_step(&CapacityPublication { next_requested_stop: None, ..stopping });
    let stale = cleanup_step(&CapacityPublication { updated_at: "12:00", ..stopping });
    let idle = cleanup_step(&rest);
    assert(close == Some(AppendCapacity::StopOrFailure) && home == Some(AppendCapacity::Delete) && stop_home is None && logged is None && withdrawn is None && stale is None && idle is None); // checks capacity_cleanup_step_rule with agent_worker_capacity_client::a_cleanup_step_uses_its_own_reserve in agent_worker_capacity::a_cleanup_step_keeps_its_custody
}

// Every other evidence stays absent, so the retry alone selects the reserve.
fn an_empty_retry_keeps_its_operation_and_counts_once(
    start: &ActiveOpLease, stop: &ActiveOpLease, delete: &ActiveOpLease, turn: &ActiveOpLease, renewed: &ActiveOpLease,
)
    requires
        lease_facts(start).1 is StartAgent, lease_facts(stop).1 is StopAgent, lease_facts(delete).1 is DeleteAgent,
        lease_facts(turn).1 is Turn, lease_facts(renewed) != lease_facts(start),
{
    let noise = [CapacityLog::Other];
    let rest = resting(Some(start), &[], &[], &[], &[]);
    let retry = CapacityPublication {
        status: AgentStatus::Starting, next_status: AgentStatus::Starting, attempts: 4, next_attempts: 5, ..rest
    };
    let exact = empty_retry(&retry);
    let stopping = empty_retry(&CapacityPublication { lease: Some(stop), next_lease: Some(stop), ..retry });
    let deleting = empty_retry(&CapacityPublication { lease: Some(delete), next_lease: Some(delete), ..retry });
    let last = empty_retry(&CapacityPublication { attempts: u32::MAX, next_attempts: u32::MAX, ..retry });
    let uncounted = empty_retry(&CapacityPublication { next_attempts: 4, ..retry });
    let twice = empty_retry(&CapacityPublication { next_attempts: 6, ..retry });
    let logged = empty_retry(&CapacityPublication { logs: &noise, ..retry });
    let moved = empty_retry(&CapacityPublication { next_status: AgentStatus::Failed, ..retry });
    let working = empty_retry(&CapacityPublication { lease: Some(turn), next_lease: Some(turn), ..retry });
    let replaced = empty_retry(&CapacityPublication { next_lease: Some(renewed), ..retry });
    let released = empty_retry(&CapacityPublication { next_lease: None, ..retry });
    assert(exact && stopping && deleting && last && !uncounted && !twice && !logged && !moved && !working && !replaced && !released); // checks capacity_empty_retry_rule with agent_worker_capacity_client::an_empty_retry_keeps_its_operation_and_counts_once in agent_worker_capacity::an_empty_retry_keeps_its_operation_and_counts_once
}

fn an_untouched_reservation_has_no_effect_at_all() {
    let receipts = [CapacityReceipt { effect: CapacityEffect::AddWorktree, operation: "a", request: "b", completed_at: "12:00" }];
    let debts = [CapacityDebt { effect: CapacityEffect::MaterializeHome, operation: "a", request: &[97u8] }];
    let rest = resting(None, &[], &[], &[], &[]);
    let stored = CapacityPreparation { lifecycle_origin: true, ..rest.preparation };
    let fresh = CapacityPublication { preparation: stored, ..rest };
    let exact = preparation_untouched(&fresh);
    let manual = preparation_untouched(&rest);
    let receipt = preparation_untouched(&CapacityPublication { receipts: &receipts, ..fresh });
    let debt = preparation_untouched(&CapacityPublication { preparation: CapacityPreparation { debts: &debts, ..stored }, ..fresh });
    let resolved = preparation_untouched(&CapacityPublication { preparation: CapacityPreparation { resolved_skills: Some(0), ..stored }, ..fresh });
    let warm = preparation_untouched(&CapacityPublication { preparation: CapacityPreparation { warm_conversation: true, ..stored }, ..fresh });
    let live = preparation_untouched(&CapacityPublication { preparation: CapacityPreparation { live_skills: 1, ..stored }, ..fresh });
    let conversation = preparation_untouched(&CapacityPublication { preparation: CapacityPreparation { conversation: true, ..stored }, ..fresh });
    let generation = preparation_untouched(&CapacityPublication { preparation: CapacityPreparation { runtime_generation: Some(0), ..stored }, ..fresh });
    let turn = preparation_untouched(&CapacityPublication { preparation: CapacityPreparation { active_turn: Some(0), ..stored }, ..fresh });
    let operation = preparation_untouched(&CapacityPublication { preparation: CapacityPreparation { operation: true, ..stored }, ..fresh });
    let queued = preparation_untouched(&CapacityPublication { preparation: CapacityPreparation { queued_messages: 1, ..stored }, ..fresh });
    let ready = preparation_untouched(&CapacityPublication { preparation: CapacityPreparation { ready: true, ..stored }, ..fresh });
    assert(exact && !manual && !receipt && !debt && !resolved && !warm && !live && !conversation && !generation && !turn && !operation && !queued && !ready); // checks capacity_untouched_rule with agent_worker_capacity_client::an_untouched_reservation_has_no_effect_at_all in agent_worker_capacity::an_untouched_reservation_has_no_effect_at_all
}

fn settled_work_has_nothing_left_to_do(start: &ActiveOpLease) {
    let rest = resting(None, &[], &[], &[], &[]);
    let exact = work_settled(&rest);
    let installed = work_settled(&CapacityPublication { next_last_skill: Some(CapacitySkill::Installed), ..rest });
    let failed = work_settled(&CapacityPublication { next_last_skill: Some(CapacitySkill::Failed), ..rest });
    let pending = work_settled(&CapacityPublication { next_last_skill: Some(CapacitySkill::Pending), ..rest });
    let held = work_settled(&CapacityPublication { next_lease: Some(start), ..rest });
    let debt = work_settled(&CapacityPublication { next_debts: 1, ..rest });
    let deferred = work_settled(&CapacityPublication { next_cleanup_deferred: true, ..rest });
    assert(exact && installed && failed && !pending && !held && !debt && !deferred); // checks capacity_settled_rule with agent_worker_capacity_client::settled_work_has_nothing_left_to_do in agent_worker_capacity::settled_work_has_nothing_left_to_do
}

fn ordinary_work_never_uses_a_reserve(p: &CapacityPublication<'_>, stop: &ActiveOpLease, start: &ActiveOpLease, delete: &ActiveOpLease)
    requires
        p.status is Ready, p.next_status is Working, lease_facts(stop).1 is StopAgent, lease_facts(stop).2 == 7,
        lease_facts(start).1 is StartAgent, lease_facts(delete).1 is DeleteAgent,
{
    let ordinary = publication_reserve(p, "full");
    let logs = [CapacityLog::Stopped { reason: "owner" }];
    let rest = resting(Some(stop), &logs, &[], &[], &[]);
    let stopped = CapacityPublication {
        status: AgentStatus::Stopping, next_status: AgentStatus::Stopped, stop_reason: Some("owner"),
        stopped_at: Some("12:01"), ..rest
    };
    let complete = publication_reserve(&stopped, "full");
    let unproved = publication_reserve(&CapacityPublication { stop_reason: None, ..stopped }, "full");
    let idle = resting(Some(start), &[], &[], &[], &[]);
    let retry = CapacityPublication {
        status: AgentStatus::Starting, next_status: AgentStatus::Starting, attempts: 4, next_attempts: 5, ..idle
    };
    let startup = publication_reserve(&retry, "full");
    let stopping = publication_reserve(&CapacityPublication {
        lease: Some(stop), next_lease: Some(stop), status: AgentStatus::Stopping, next_status: AgentStatus::Stopping, ..retry }, "full");
    let removal = publication_reserve(&CapacityPublication {
        lease: Some(delete), next_lease: Some(delete), status: AgentStatus::Deleting, next_status: AgentStatus::Deleting, ..retry }, "full");
    let logged = publication_reserve(&CapacityPublication { logs: &logs, ..retry }, "full");
    let moved = publication_reserve(&CapacityPublication { next_status: AgentStatus::Ready, ..retry }, "full");
    let released = publication_reserve(&CapacityPublication { next_lease: None, ..retry }, "full");
    let uncounted = publication_reserve(&CapacityPublication { next_attempts: 4, ..retry }, "full");
    assert(ordinary is Normal && complete is StopOrFailure && unproved is Normal && startup is Delete && stopping is StopOrFailure && removal is Delete && logged is Normal && moved is Normal && released is Normal && uncounted is Normal); // checks capacity_publication_rule with agent_worker_capacity_client::ordinary_work_never_uses_a_reserve in agent_worker_capacity::ordinary_publications_keep_the_normal_budget
}

fn only_a_requested_stop_crosses_the_ceiling(stop: &ActiveOpLease)
    requires lease_facts(stop).1 is StopAgent, lease_facts(stop).2 == 7,
{
    let logs = [CapacityLog::Stopped { reason: "owner" }];
    let rest = resting(Some(stop), &logs, &[], &[], &[]);
    let stopped = CapacityPublication {
        status: AgentStatus::Stopping, next_status: AgentStatus::Stopped, requested_stop: Some("owner"),
        stop_reason: Some("owner"), stopped_at: Some("12:01"), ..rest
    };
    let exact = stop_may_use_delete(&stopped);
    let unrequested = stop_may_use_delete(&CapacityPublication { requested_stop: None, ..stopped });
    let unproved = stop_may_use_delete(&CapacityPublication { stop_reason: None, ..stopped });
    let empty = resting(Some(stop), &[], &[], &[], &[]);
    let again = CapacityPublication {
        status: AgentStatus::Stopping, next_status: AgentStatus::Stopping, requested_stop: Some("owner"),
        attempts: 4, next_attempts: 5, ..empty
    };
    let retry = stop_may_use_delete(&again);
    let logged = stop_may_use_delete(&CapacityPublication { logs: &logs, ..again });
    let uncounted = stop_may_use_delete(&CapacityPublication { next_attempts: 4, ..again });
    let released = stop_may_use_delete(&CapacityPublication { next_lease: None, ..again });
    let stale = stop_may_use_delete(&CapacityPublication { fence: 6, ..again });
    assert(exact && retry && !unrequested && !unproved && !logged && !uncounted && !released && !stale); // checks capacity_stop_overflow_rule with agent_worker_capacity_client::only_a_requested_stop_crosses_the_ceiling in agent_worker_capacity::only_a_requested_stop_crosses_its_ceiling
}

}
