use cma_conversation_service::execution_policy::*;

verus! {

pub fn borrows_exact_readback_fields(agent: &String, command: &String, holder: &String, fence: u64) {
    let original_agent = "agt A".to_owned();
    let original_command = "cmd B".to_owned();
    let original_holder = "worker C".to_owned();
    let borrowed = borrow_readback_claim(&original_agent, &original_command, &original_holder, 17);
    assert(borrowed.agent@ == "agt A"@); // checks borrow_readback_claim_rule with borrows_exact_readback_fields in readback_projection_keeps_all_original_fields
    assert(borrowed.command@ == "cmd B"@ && borrowed.holder@ == "worker C"@ && borrowed.fence == 17);
    let actual = borrow_readback_claim(agent, command, holder, fence);
    assert(actual.agent@ == agent@ && actual.command@ == command@ && actual.holder@ == holder@ && actual.fence == fence);
}

pub fn renewed_readback_preserves_the_exact_claim(expected: ReadbackClaim<'_>, observed: ReadbackClaim<'_>) {
    let claim = ReadbackClaim { agent: "agent", command: "command", holder: "one", fence: 7 };
    let successor = ReadbackClaim { fence: 8, ..claim };
    let stale = same_readback_claim(Some(claim), Some(successor));
    assert(!stale); // checks readback_claim_rule with renewed_readback_preserves_the_exact_claim in command_fast_paths_keep_exact_authority_and_queue_window
    let unchanged = same_readback_claim(Some(claim), Some(claim));
    assert(unchanged);
    let absent = same_readback_claim(Some(claim), None);
    assert(!absent);
    let equal = same_readback_claim(Some(expected), Some(observed));
    assert(equal <==> expected.agent@ == observed.agent@ && expected.command@ == observed.command@ && expected.holder@ == observed.holder@ && expected.fence == observed.fence);
}

pub fn short_lease_requires_durable_readback(current: bool, target: bool, window: Option<QueueLeaseWindow>) {
    let selected = command_readback_route(current, target, window);
    let exact = QueueLeaseWindow { expiry: "deadline", deadline: "deadline", expiry_second: None, deadline_second: None };
    let short = QueueLeaseWindow { expiry: "x", deadline: "deadline", expiry_second: Some(10), deadline_second: Some(11) };
    let same_text = command_readback_route(true, true, Some(exact));
    let too_short = command_readback_route(true, true, Some(short));
    let stale = command_readback_route(false, true, Some(exact));
    proof { reveal_strlit("x"); reveal_strlit("deadline"); }
    assert((selected is ReuseInterruptClaim ==> current && target) && same_text is ReuseInterruptClaim && too_short is ReadDurableClaim && stale is Reauthorize); // checks command_readback_route_rule with short_lease_requires_durable_readback in command_fast_paths_keep_exact_authority_and_queue_window
}

pub fn claim_route_keeps_exact_authority_and_requires_a_covering_lease(authority: u64) {
    let equal = QueueLeaseWindow { expiry: "same", deadline: "same", expiry_second: None, deadline_second: None };
    let short = QueueLeaseWindow { expiry: "short", deadline: "same", expiry_second: Some(8), deadline_second: Some(9) };
    let interrupt = command_claim_route(Some(authority), true, Some(equal));
    let ordinary = command_claim_route(Some(73u64), false, Some(equal));
    let short_interrupt = command_claim_route(Some(91u64), true, Some(short));
    let no_authority = command_claim_route::<u64>(None, true, Some(equal));
    proof { reveal_strlit("same"); reveal_strlit("short"); }
    assert(interrupt == CommandClaimRoute::ReuseInterruptClaim(authority) && ordinary == CommandClaimRoute::ReadDurableClaim(73u64) && short_interrupt == CommandClaimRoute::ReadDurableClaim(91u64) && no_authority == CommandClaimRoute::Reauthorize); // checks command_claim_route_rule with claim_route_keeps_exact_authority_and_requires_a_covering_lease in command_fast_paths_keep_exact_authority_and_queue_window
}

pub fn wait_and_startup_do_not_use_cached_lineage() {
    let ready = cached_lineage_route(CachedLineage::Eligible, false, true, false, true, true);
    let startup = cached_lineage_route(CachedLineage::Eligible, false, true, true, true, true);
    let wait = cached_lineage_route(CachedLineage::WaitingForTurn, true, true, false, true, true);
    assert(ready is UseCachedLineage && startup is InspectCurrentLineage && wait is WaitForTurn); // checks cached_lineage_route_rule with wait_and_startup_do_not_use_cached_lineage in command_fast_paths_keep_exact_authority_and_queue_window
}

pub fn interrupts_expire_at_the_exact_deadline(deadline: Option<u64>, observed: Option<u64>) {
    let expired = interrupt_queue_expired(true, deadline, observed);
    let before = interrupt_queue_expired(true, Some(11), Some(10));
    let at = interrupt_queue_expired(true, Some(11), Some(11));
    let ordinary = interrupt_queue_expired(false, Some(11), Some(12));
    assert((expired ==> deadline is Some && observed is Some && observed->Some_0 >= deadline->Some_0) && !before && at && !ordinary); // checks interrupt_expiry_rule with interrupts_expire_at_the_exact_deadline in command_fast_paths_keep_exact_authority_and_queue_window
}

pub fn executable_continuation_must_have_guard(
    authorization: AuthorizedCommand<u64, u64>,
    continuation: bool,
    guard: Option<u32>,
) {
    let missing = authorized_command_route(AuthorizedCommand::<u64, u64>::Execute(13), true, None::<u32>);
    assert(missing is RefuseMissingGuard); // checks authorized_command_route_rule with executable_continuation_must_have_guard in command_fast_paths_keep_exact_authority_and_queue_window
    let retained = authorized_command_route(AuthorizedCommand::<u64, u64>::Revive(31), true, None::<u32>);
    assert(retained == AuthorizedCommandRoute::ReturnRevival(31));
    let attach = authorized_command_route(AuthorizedCommand::<u64, u64>::Execute(13), true, Some(19u32));
    assert(attach == AuthorizedCommandRoute::AttachSourceGuard(13, 19));
    let ordinary = authorized_command_route(AuthorizedCommand::<u64, u64>::Execute(13), false, Some(19u32));
    assert(ordinary == AuthorizedCommandRoute::Execute(13));
    let result = authorized_command_route(authorization, continuation, guard);
    if let AuthorizedCommandRoute::AttachSourceGuard(authority, source) = result {
        assert(authorization == AuthorizedCommand::Execute(authority) && continuation && guard == Some(source));
    }
}

pub fn check_queued_authority_readiness(
    observed: Result<AuthorizedCommand<u64, u64>, u32>,
) {
    let revival = queued_authority_readiness::<u64, u64, u32>(Ok(AuthorizedCommand::Revive(31)));
    assert(revival == Ok((QueuedAuthorityReadiness::NeedsPreparation, AuthorizedCommand::Revive(31)))); // checks queued_authority_readiness_rule with check_queued_authority_readiness in queued_authority_keeps_readiness_evidence
    let executable = queued_authority_readiness::<u64, u64, u32>(Ok(AuthorizedCommand::Execute(13)));
    assert(executable == Ok((QueuedAuthorityReadiness::Ready, AuthorizedCommand::Execute(13))));
    let refused = queued_authority_readiness::<u64, u64, u32>(Err(19));
    assert(refused == Err(19));
    let result = queued_authority_readiness(observed);
    if let Err(refusal) = result {
        assert(observed == Err(refusal));
    }
}

pub fn executable_reauthorization_keeps_the_proof_and_refusal(
    observed: Result<AuthorizedCommand<u64, u64>, Option<u32>>,
) {
    let refused = requested_execution_authority::<u64, u64, u32>(Err(Some(19)));
    assert(refused == Err(Some(19))); // checks requested_execution_authority_rule with executable_reauthorization_keeps_the_proof_and_refusal in reauthorization_keeps_execution_and_exact_refusal
    let execution = requested_execution_authority::<u64, u64, u32>(Ok(AuthorizedCommand::Execute(13)));
    assert(execution == Ok(13));
    let revival = requested_execution_authority::<u64, u64, u32>(Ok(AuthorizedCommand::Revive(31)));
    assert(revival == Err(None));
    let unchecked = requested_execution_authority::<u64, u64, u32>(Err(None));
    assert(unchecked == Err(None));
    let result = requested_execution_authority(observed);
    if let Ok(proof) = result {
        assert(observed == Ok(AuthorizedCommand::Execute(proof)));
    }
    if let Err(Some(code)) = result {
        assert(observed == Err(Some(code)));
    }
}

pub fn dispatch_conflicts_recheck_only_before_expiry(observed: CommandDispatchObservation<u32>) {
    let late = command_dispatch_result::<u32>(CommandDispatchObservation::Conflict { expired: true });
    assert(late is QueueTimeout); // checks command_dispatch_result_rule with dispatch_conflicts_recheck_only_before_expiry in command_dispatch_rechecks_only_an_in_window_conflict
    let on_time = command_dispatch_result::<u32>(CommandDispatchObservation::Conflict { expired: false });
    assert(on_time is InspectCurrentTarget);
    let finished = command_dispatch_result::<u32>(CommandDispatchObservation::Completed);
    assert(finished is Finished);
    let failed = command_dispatch_result(CommandDispatchObservation::OtherFailure(23u32));
    assert(failed == CommandDispatchAction::Classify(23));
    let result = command_dispatch_result(observed);
    if let CommandDispatchAction::Classify(error) = result {
        assert(observed == CommandDispatchObservation::OtherFailure(error));
    }
}

pub fn conflict_recheck_returns_the_original_terminal_code(observed: Result<(), Option<u32>>) {
    let refused = conflict_target_outcome(Err(Some(17u32)));
    assert(refused == ConflictTargetOutcome::Reject(17)); // checks conflict_target_outcome_rule with conflict_recheck_returns_the_original_terminal_code in command_dispatch_rechecks_only_an_in_window_conflict
    let available = conflict_target_outcome::<u32>(Ok(()));
    assert(available is Retry);
    let unavailable = conflict_target_outcome::<u32>(Err(None));
    assert(unavailable is Retry);
    let result = conflict_target_outcome(observed);
    if let ConflictTargetOutcome::Reject(code) = result {
        assert(observed == Err(Some(code)));
    }
}

pub fn snapshot_target_requires_the_original_agent_and_parent(agent: Option<&u64>, parent: &u64) {
    let present = current_command_target(Some(&17u64), &23u64);
    assert(present == Some((&17u64, &23u64))); // checks current_command_target_rule with snapshot_target_requires_the_original_agent_and_parent in command_target_requires_an_agent_in_the_current_snapshot
    let missing = current_command_target::<u64, u64>(None, &23u64);
    assert(missing is None);
    let actual = current_command_target(agent, parent);
    if let Some((target, sandbox)) = actual {
        assert(agent == Some(target) && sandbox == parent);
    }
}

pub fn trigger_readiness_retains_the_actual_result(observed: Result<(), Option<u32>>) {
    let rejected = trigger_claim_readiness(Err(Some(43u32)));
    assert(rejected == TriggerClaimReadiness::Reject(43)); // checks trigger_claim_readiness_rule with trigger_readiness_retains_the_actual_result in trigger_claim_readiness_keeps_the_original_refusal
    let ready = trigger_claim_readiness::<u32>(Ok(()));
    assert(ready is Ready);
    let temporary = trigger_claim_readiness::<u32>(Err(None));
    assert(temporary is Retry);
    let actual = trigger_claim_readiness(observed);
    if let TriggerClaimReadiness::Reject(code) = actual {
        assert(observed == Err(Some(code)));
    }
}
} // verus!
