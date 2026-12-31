use super::pause_rules::optional_text;

verus! {

pub open spec fn reopen_attempt_policy_rule(attempt: ReopenAttempt, operation_deadline_ms: i64, result: (ReopenOperation, bool, i64)) -> bool {
    let rollback = attempt is UpdateRollback;
    result.0 == (if attempt == ReopenAttempt::Revive { ReopenOperation::Revive } else { ReopenOperation::Update })
        && result.1 == !rollback
        && match attempt {
            ReopenAttempt::UpdateRollback { deadline_at_ms } => result.2 == deadline_at_ms,
            _ => result.2 == operation_deadline_ms,
        }
}

pub open spec fn reopen_action_rule(operation: ReopenOperation, executing: bool, result: Option<&str>) -> bool {
    (result == Some("revive.restore_reopen_batch")) == (operation == ReopenOperation::Revive && executing)
    && (result == Some("update.target.restore_reopen_batch")) == (operation == ReopenOperation::Update && executing)
    && (result == Some("update.rollback.restore_reopen_batch")) == (operation == ReopenOperation::Update && !executing)
    && result.is_none() == !(operation == ReopenOperation::Update || operation == ReopenOperation::Revive && executing)
}

pub open spec fn reopen_admission_rule(facts: ReopenAdmission<'_>, result: bool) -> bool {
    result == (facts.operation_matches && facts.phase_matches && facts.home_valid
        && facts.now_ms < facts.lease_until_ms && facts.now_ms < facts.attempt_deadline_ms
        && facts.owner_epoch > 0 && facts.sandbox_id@.len() > 0 && facts.generation > 0
        && facts.boot_id@.len() == 32
        && forall|i: int| 0 <= i < 32 ==> crate::rules::lower_hex(facts.boot_id@[i]))
}

pub open spec fn reopen_origin_rule(originating_fence: u64, recorded: &str, requested: &str, result: bool) -> bool {
    result == (originating_fence > 0 && requested@ == recorded@)
}

pub open spec fn reopen_slot_rule(slot: ReopenSlot<'_>, sandbox: &str, agent: &str, conversation: &str, previous: Option<&str>, result: bool) -> bool {
    result == (conversation@.len() > 0 && optional_text(previous) != Some(agent@)
        && (slot.paused, slot.sandbox_id@, slot.agent_id@, optional_text(slot.conversation))
            == (true, sandbox@, agent@, Some(conversation@)))
}

pub open spec fn position_fields(position: ReopenPosition<'_>) -> (Seq<char>, Seq<char>, Seq<char>, Seq<char>, u64, Option<Seq<char>>, u64, Option<u64>) {
    (position.agent_id@, position.owner@, position.workspace@, position.worktree@,
        position.revision, optional_text(position.conversation), position.sequence, position.generation)
}

pub open spec fn reopen_position_rule(expected: ReopenPosition<'_>, observed: ReopenPosition<'_>, result: bool) -> bool {
    result == (position_fields(expected) == position_fields(observed))
}

pub open spec fn reopen_custody_rule(admitted: ReopenClaim<'_>, current: ReopenClaim<'_>, leg_matches: bool, runtime_matches: bool, now_ms: i64, lease_until_ms: i64, attempt_deadline_ms: i64, result: ReopenCustody) -> bool {
    let same_claim = (current.operation_id@, current.owner@, current.deadline_ms, current.epoch)
        == (admitted.operation_id@, admitted.owner@, admitted.deadline_ms, admitted.epoch);
    let live = now_ms < lease_until_ms && now_ms < attempt_deadline_ms;
    match result {
        ReopenCustody::StaleFence(fence) => current.fence != admitted.fence && fence == current.fence,
        ReopenCustody::Current => current.fence == admitted.fence && same_claim && leg_matches && runtime_matches && live,
        ReopenCustody::Changed => current.fence == admitted.fence && !(same_claim && leg_matches && runtime_matches && live),
    }
}

pub open spec fn reopen_dispatch_rule(recorded: (&str, &str), requested: (&str, &str), result: bool) -> bool {
    result == ((recorded.0@, recorded.1@) == (requested.0@, requested.1@))
}

pub open spec fn reopen_receiver_rule(expected_boot: &str, observed_boot: &str, installed: bool, credentials_ready: bool, restore_pending: bool, result: bool) -> bool {
    result == ((observed_boot@, installed, credentials_ready, restore_pending) == (expected_boot@, true, true, false))
}

pub open spec fn reopen_participants_rule(admitted_count: usize, paused_count: usize, positions_match: bool, result: bool) -> bool {
    result == ((admitted_count, positions_match) == (paused_count, true))
}

pub open spec fn reopen_handle_rule(dispatched: &str, current: &str, result: bool) -> bool {
    result == (dispatched@ == current@)
}

pub open spec fn reopen_receiver_fields(receiver: ReopenReceiver<'_>) -> (Seq<char>, u64, Seq<char>, Seq<char>, u64) {
    (receiver.sandbox@, receiver.generation, receiver.home@, receiver.boot@, receiver.originating_fence)
}

pub open spec fn reopen_provenance_rule(recorded: Option<ReopenReceiver<'_>>, observed: ReopenReceiver<'_>, result: bool) -> bool {
    result == (recorded.is_some() && reopen_receiver_fields(recorded.unwrap()) == reopen_receiver_fields(observed))
}

pub open spec fn native_reopen_choice_rule(
    expected: Option<(u64, &str)>, runtime_operation: &str, fence: u64,
    application_revision: Option<u64>, active_turn: Option<u64>, result: bool,
) -> bool {
    result == (application_revision is None && active_turn is None && expected is Some
        && expected->Some_0.0 == fence && expected->Some_0.1@ == runtime_operation@)
}

}
