use crate::rules::lower_hex_rule;
use cma_sandbox_domain::lease::lease_facts;
use cma_sandbox_domain::status::agent_live;

verus! {

pub open spec fn capacity_text(value: Option<&str>) -> Option<Seq<char>> {
    match value { Some(text) => Some(text@), None => None }
}

pub open spec fn capacity_kind(lease: Option<&ActiveOpLease>) -> Option<MajorOpKind> {
    match lease { Some(lease) => Some(lease_facts(lease).1), None => None }
}

// The stored operation has this kind, and the publication carries its current fence.
pub open spec fn capacity_operation(p: &CapacityPublication, kind: MajorOpKind) -> bool {
    p.lease matches Some(lease) && lease_facts(lease).1 == kind && lease_facts(lease).2 == p.fence
}

pub open spec fn capacity_same_status_rule(left: AgentStatus, right: AgentStatus, same: bool) -> bool {
    same <==> left == right
}

pub open spec fn capacity_same_effect_rule(left: CapacityEffect, right: CapacityEffect, same: bool) -> bool {
    same <==> left == right
}

pub open spec fn capacity_transition_event_rule(
    p: &CapacityPublication, terminal: AgentStatus, valid: bool,
) -> bool {
    valid <==> match p.event {
        CapacityEvent::Absent => true,
        CapacityEvent::StatusChanged { agent, from, to } =>
            agent@ == p.agent@ && from == p.status && to == terminal,
        CapacityEvent::Deleted { .. } | CapacityEvent::Other => false,
    }
}

pub open spec fn capacity_operation_fence_rule(p: &CapacityPublication, stop: bool, held: bool) -> bool {
    held <==> capacity_operation(p, if stop { MajorOpKind::StopAgent } else { MajorOpKind::DeleteAgent })
}

// Only a possible interrupted turn and its undelivered first message may precede the Stop marker.
pub open spec fn capacity_stop_batch(logs: Seq<CapacityLog>, reason: Seq<char>) -> bool {
    &&& 1 <= logs.len() <= 3
    &&& logs.last() matches CapacityLog::Stopped { reason: logged } && logged@ == reason
    &&& (logs.len() > 1 ==> logs[0] is TurnInterrupted)
    &&& (logs.len() > 2 ==> logs[1] == (CapacityLog::FirstMessageChanged { state: FirstMessageDelivery::Failed }))
}

pub open spec fn capacity_stop_evidence_rule(p: &CapacityPublication, valid: bool) -> bool {
    valid <==> {
        &&& p.status is Stopping && p.next_status is Stopped
        &&& capacity_operation(p, MajorOpKind::StopAgent)
        &&& p.stop_reason matches Some(reason) && capacity_stop_batch(p.logs@, reason@)
        &&& capacity_text(p.stopped_at) == Some(p.appended_at@) && p.updated_at@ == p.appended_at@
        &&& p.next_requested_stop is None
        &&& capacity_transition_event_rule(p, AgentStatus::Stopped, true)
    }
}

pub open spec fn capacity_delete_evidence_rule(p: &CapacityPublication, valid: bool) -> bool {
    valid <==> {
        &&& p.status is Deleting && p.next_status is Deleted
        &&& capacity_operation(p, MajorOpKind::DeleteAgent)
        &&& p.logs@.len() == 1 && p.logs@[0] is Deleted
        &&& capacity_text(p.deleted_at) == Some(p.appended_at@) && p.updated_at@ == p.appended_at@
        &&& (p.event is Absent || (p.event matches CapacityEvent::Deleted { agent } && agent@ == p.agent@))
    }
}

pub open spec fn capacity_open_debt(debt: CapacityDebt, operation: Seq<char>) -> bool {
    debt.effect is OpenConversation && debt.operation@ == operation
        && lower_hex_rule(debt.request@, true)
}

pub open spec fn capacity_open_intent_rule(p: &CapacityPublication, open: bool) -> bool {
    open <==> {
        &&& p.lease matches Some(lease) && lease_facts(lease).1 is StartAgent && lease_facts(lease).7 is Executing
        &&& p.preparation.open_operation matches Some(operation) && exists |i: int|
            0 <= i < p.preparation.debts@.len() && capacity_open_debt(#[trigger] p.preparation.debts@[i], operation@)
    }
}

pub open spec fn capacity_effect_recorded_rule(
    receipts: &[CapacityReceipt], effect: CapacityEffect, found: bool,
) -> bool {
    found <==> exists |i: int| 0 <= i < receipts@.len() && (#[trigger] receipts@[i]).effect == effect
}

// Every runtime effect leaves a receipt, a debt or one of these observations.
pub open spec fn capacity_untouched_rule(p: &CapacityPublication, untouched: bool) -> bool {
    let stored = p.preparation;
    untouched <==> {
        &&& stored.lifecycle_origin && !stored.ready
        &&& p.receipts@.len() == 0 && stored.debts@.len() == 0
        &&& stored.resolved_skills is None && stored.live_skills == 0
        &&& !stored.warm_conversation && !stored.conversation && stored.runtime_generation is None
        &&& stored.active_turn is None && !stored.operation && stored.queued_messages == 0
    }
}

// Open intent and the Open receipt end every earlier preparation step.
pub open spec fn capacity_preparation_stage_rule(
    p: &CapacityPublication, stage: CapacityStage, valid: bool,
) -> bool {
    let intent = capacity_open_intent_rule(p, true);
    let before_open = !p.preparation.opened && !intent;
    valid <==> p.status is Starting && match stage {
        CapacityStage::WaitForWorkspace => capacity_untouched_rule(p, true),
        CapacityStage::OpenConversation => intent,
        CapacityStage::PublishReady => p.preparation.opened,
        CapacityStage::InstallSkill => before_open && (p.preparation.resolved_skills matches Some(count) && count > 0),
        CapacityStage::AddWorktree =>
            before_open && capacity_effect_recorded_rule(p.receipts, CapacityEffect::AddWorktree, false),
        CapacityStage::MaterializeHome =>
            before_open && capacity_effect_recorded_rule(p.receipts, CapacityEffect::MaterializeHome, false),
    }
}

// StartAgent reports its reached step. Turn reports exhausted capacity. No other operation reports a failure here.
pub open spec fn capacity_logged_failure_rule(
    p: &CapacityPublication, operation: Option<MajorOpKind>, logged: Option<CapacityFailure>,
) -> bool {
    let expected = if p.logs@.len() != 1 { None } else {
        match p.logs@[0] {
            CapacityLog::PreparationFailed { stage, failure }
                if operation == Some(MajorOpKind::StartAgent)
                    && capacity_preparation_stage_rule(p, stage, true) => Some(failure),
            CapacityLog::CapacityExhausted { failure } if operation == Some(MajorOpKind::Turn) => Some(failure),
            _ => None,
        }
    };
    logged == expected
}

pub open spec fn capacity_failure_retained_rule(
    p: &CapacityPublication, operation: Option<MajorOpKind>, same: bool,
) -> bool {
    same <==> exists |logged: CapacityFailure| #[trigger] capacity_logged_failure_rule(p, operation, Some(logged))
        && (p.next_failure matches Some(kept) && kept.class@ == logged.class@ && kept.detail@ == logged.detail@)
}

pub open spec fn capacity_startup_failure_rule(p: &CapacityPublication, valid: bool) -> bool {
    valid <==> {
        &&& p.status is Starting && p.next_status is Failed && p.updated_at@ == p.appended_at@
        &&& capacity_failure_retained_rule(p, capacity_kind(p.lease), true)
        &&& capacity_transition_event_rule(p, AgentStatus::Failed, true)
    }
}

pub open spec fn capacity_settled_rule(p: &CapacityPublication, settled: bool) -> bool {
    settled <==> p.next_lease is None && p.next_debts == 0 && !p.next_cleanup_deferred
        && p.next_last_skill != Some(CapacitySkill::Pending)
}

pub open spec fn capacity_exhaustion_rule(
    p: &CapacityPublication, operation: Option<MajorOpKind>, class: &str, valid: bool,
) -> bool {
    valid <==> {
        &&& agent_live(p.status, true) && p.requested_stop is None
        &&& p.next_status is Failed && capacity_settled_rule(p, true) && !p.next_work_leased
        &&& p.updated_at@ == p.appended_at@
        &&& p.next_failure matches Some(kept) && kept.class@ == class@
        &&& capacity_failure_retained_rule(p, operation, true)
        &&& capacity_transition_event_rule(p, AgentStatus::Failed, true)
    }
}

pub open spec fn capacity_custody_unchanged_rule(p: &CapacityPublication, held: bool) -> bool {
    held <==> {
        &&& p.lease matches Some(before) && p.next_lease matches Some(after)
            && lease_facts(before) == lease_facts(after)
            && lease_facts(before).2 == p.fence && lease_facts(before).4 == p.holder@
    }
}

pub open spec fn capacity_same_receipt(left: CapacityReceipt, right: CapacityReceipt) -> bool {
    left.effect == right.effect && left.operation@ == right.operation@
        && left.request@ == right.request@ && left.completed_at@ == right.completed_at@
}

pub open spec fn capacity_added_receipt_rule(
    before: &[CapacityReceipt], after: &[CapacityReceipt], added: Option<CapacityReceipt>,
) -> bool {
    let extended = after@.len() == before@.len() + 1
        && forall |i: int| 0 <= i < before@.len() ==> capacity_same_receipt(#[trigger] before@[i], after@[i]);
    added == if extended { Some(after@.last()) } else { None }
}

// Stop closes only its process. Delete also removes the Home and the Worktree.
pub open spec fn capacity_cleanup_effect(p: &CapacityPublication, effect: CapacityEffect) -> Option<AppendCapacity> {
    if p.status is Stopping && p.next_status is Stopping && p.requested_stop is Some
        && capacity_operation(p, MajorOpKind::StopAgent) && effect is CloseProcess {
        Some(AppendCapacity::StopOrFailure)
    } else if p.status is Deleting && p.next_status is Deleting && capacity_operation(p, MajorOpKind::DeleteAgent)
        && (effect is CloseProcess || effect is RemoveHome || effect is RemoveWorktree) {
        Some(AppendCapacity::Delete)
    } else {
        None
    }
}

pub open spec fn capacity_cleanup_step_rule(p: &CapacityPublication, reserve: Option<AppendCapacity>) -> bool {
    let unchanged = p.logs@.len() == 0 && p.updated_at@ == p.appended_at@
        && capacity_text(p.next_requested_stop) == capacity_text(p.requested_stop)
        && capacity_custody_unchanged_rule(p, true);
    let last = p.next_receipts@.last();
    let recorded = capacity_added_receipt_rule(p.receipts, p.next_receipts, Some(last))
        && last.completed_at@ == p.appended_at@ && capacity_effect_recorded_rule(p.receipts, last.effect, false);
    reserve == if unchanged && recorded { capacity_cleanup_effect(p, last.effect) } else { None }
}

// The attempt counter stops at its largest value. A retry there keeps that value.
pub open spec fn capacity_empty_retry_rule(p: &CapacityPublication, retry: bool) -> bool {
    retry <==> {
        &&& p.lease matches Some(before) && p.next_lease matches Some(after) && lease_facts(before) == lease_facts(after)
            && (lease_facts(before).1 is StartAgent || lease_facts(before).1 is StopAgent
                || lease_facts(before).1 is DeleteAgent)
        &&& p.next_status == p.status && p.logs@.len() == 0
        &&& p.next_attempts == if p.attempts < u32::MAX { p.attempts + 1 } else { u32::MAX as int }
    }
}

// Retries add no entry. Any other publication needs evidence for the reserve that it uses.
pub open spec fn capacity_publication_rule(p: &CapacityPublication, class: &str, reserve: AppendCapacity) -> bool {
    let retry = capacity_empty_retry_rule(p, true);
    let stopping = if retry { p.status is Stopping } else {
        capacity_stop_evidence_rule(p, true) || capacity_startup_failure_rule(p, true)
            || capacity_exhaustion_rule(p, capacity_kind(p.lease), class, true)
            || capacity_cleanup_step_rule(p, Some(AppendCapacity::StopOrFailure))
    };
    let deleting = if retry { !(p.status is Stopping) } else {
        capacity_delete_evidence_rule(p, true) || capacity_cleanup_step_rule(p, Some(AppendCapacity::Delete))
    };
    match reserve {
        AppendCapacity::Delete => deleting,
        AppendCapacity::StopOrFailure => stopping && !deleting,
        AppendCapacity::Normal => !stopping && !deleting,
    }
}

pub open spec fn capacity_stop_overflow_rule(p: &CapacityPublication, allowed: bool) -> bool {
    allowed <==> {
        &&& p.status is Stopping && p.requested_stop is Some && capacity_operation(p, MajorOpKind::StopAgent)
        &&& capacity_empty_retry_rule(p, true) || capacity_stop_evidence_rule(p, true)
            || capacity_cleanup_step_rule(p, Some(AppendCapacity::StopOrFailure))
    }
}

}
