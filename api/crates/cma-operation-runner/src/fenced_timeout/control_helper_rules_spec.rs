use cma_sandbox_domain::lease::lease_facts;

verus! {

pub open spec fn control_claim_matches_rule(
    expected: ControlAgentIdentity<'_>, observed: ControlAgentIdentity<'_>, kind: MajorOpKind,
    valid: bool,
) -> bool {
    let identity = (expected.owner@, expected.sandbox@, expected.workspace@, expected.worktree@, expected.status)
        == (observed.owner@, observed.sandbox@, observed.workspace@, observed.worktree@, observed.status);
    valid <==> identity && (
        kind is StopAgent && observed.status is Stopping
        || kind is RestartAgent && observed.status is Restarting
    )
}

pub open spec fn control_slot_matches_rule(
    agent: &str, writer: u64, phase: OpExecPhase, target: Option<(&str, u64)>, valid: bool,
) -> bool {
    valid <==> phase is Executing && (target matches Some((slot, fence))
        && (slot@, fence) == (agent@, writer))
}

pub open spec fn control_receiver_rule(
    expected: &ControlReceiver<'_>, observed: &ObservedControlReceiver<'_>,
    step: ControlReceiverStep,
) -> bool {
    let place = (observed.workspace@, observed.worktree@) == (expected.workspace@, expected.worktree@)
        && (observed.assigned_agent matches Some(agent) && agent@ == expected.agent@);
    let runtime = observed.runtime matches Some((runtime, Some(boot), Some(generation)))
        && (runtime@, boot@, generation) == (expected.runtime@, expected.boot@, expected.generation);
    let home = observed.home matches Some(Some(path)) && path@ == expected.home@;
    let workspace = observed.workspace_status is Ready || observed.workspace_status is Removing;
    let sandbox = observed.sandbox_status is Active || observed.sandbox_status is Provisioning;
    &&& (step is ReadHome <==> place && runtime && observed.home is None)
    &&& (step is Superseded <==> !place || !runtime || observed.home is Some && !(home && workspace))
    &&& (step is AwaitingQuiescence <==> place && runtime && home && workspace && !sandbox)
    &&& (step is Proceed <==> place && runtime && home && workspace && sandbox)
}

pub open spec fn compatible_control_lease(earlier: &ActiveOpLease, observed: &ActiveOpLease) -> bool {
    let previous = lease_facts(earlier);
    let latest = lease_facts(observed);
    latest.0 == previous.0 && latest.1 == previous.1 && latest.2 == previous.2
        && latest.3 == previous.3 && latest.4 == previous.4 && latest.5 >= previous.5
        && latest.6 == previous.6 && latest.7 == previous.7
}

pub open spec fn confirmed_control_lease_rule<'a>(
    original: &'a ActiveOpLease, watched: Option<Option<&'a ActiveOpLease>>,
    held: Option<&'a ActiveOpLease>,
) -> bool {
    let compatible = watched matches Some(Some(current)) && compatible_control_lease(original, current);
    &&& (watched is None ==> held == Some(original))
    &&& (compatible ==> watched == Some(held))
    &&& (held is None <==> watched is Some && !compatible)
}

#[verifier::prophetic]
pub open spec fn control_comparison<'a, A, F: FnOnce(&'a A, &'a A) -> bool>(
    pair: (&'a A, &'a A), equal: F,
) -> bool {
    &&& equal.requires(pair)
    &&& forall |one: bool, other: bool| #[trigger] equal.ensures(pair, one)
        && #[trigger] equal.ensures(pair, other) ==> one == other
}

#[verifier::prophetic]
pub open spec fn comparison_equal<'a, A, F: FnOnce(&'a A, &'a A) -> bool>(
    pair: (&'a A, &'a A), equal: F,
) -> bool {
    exists |answer: bool| #[trigger] equal.ensures(pair, answer) && answer
}

#[verifier::prophetic]
pub open spec fn renewed_control_agent_rule<'a, A, F: FnOnce(&'a A, &'a A) -> bool>(
    persisted: Option<&ActiveOpLease>, held: &ActiveOpLease, earlier: Option<&ActiveOpLease>,
    current: &'a A, expected: &'a A, equal: F, valid: bool,
) -> bool {
    valid <==> (persisted matches Some(stored)
        && compatible_control_lease(held, stored)
        && (earlier is None || (earlier matches Some(earlier) && compatible_control_lease(earlier, stored)))
        && comparison_equal((current, expected), equal))
}

pub open spec fn owner_stop_entry_rule(
    kind: MajorOpKind, phase: OpExecPhase, status: AgentStatus, active_turn: Option<u64>,
    lineage_authorized: bool, valid: bool,
) -> bool {
    valid <==> kind is StopAgent && phase is Executing && status is Stopping
        && active_turn is None && lineage_authorized
}

#[verifier::prophetic]
pub open spec fn undispatched_stop_entry_rule<'a, F: FnOnce(&'a ActiveOpLease, &'a ActiveOpLease) -> bool>(
    qualified: bool, status: AgentStatus, revision: u64, expected: u64,
    observed: Option<&'a ActiveOpLease>, lease: &'a ActiveOpLease, equal: F, valid: bool,
) -> bool {
    valid <==> qualified && status is Stopping && revision == expected
        && (observed matches Some(stored) && comparison_equal((stored, lease), equal))
        && lease_facts(lease).1 is StopAgent && lease_facts(lease).7 is Executing
}

pub open spec fn owner_turn_rule(
    status: AgentStatus, owner: Option<StopReason>, kind: Option<MajorOpKind>, active: Option<u64>,
    turn: Option<u64>,
) -> bool {
    let owner_stop = status is Stopping && (owner matches Some(StopReason::Owner)) && (kind matches Some(MajorOpKind::StopAgent));
    &&& (owner_stop ==> turn == active)
    &&& (turn is None <==> !owner_stop || active is None)
}

pub open spec fn interrupted_first_message_rule(
    state: FirstMessageDelivery, dispatched: Option<u64>, interrupted: u64, valid: bool,
) -> bool {
    valid <==> !(state is Completed || state is Failed) && dispatched == Some(interrupted)
}

pub open spec fn owner_stop_logs_rule<T>(
    interruption: Option<(u64, T)>, first: Option<Option<T>>, plan: OwnerStopLogs<T>,
) -> bool {
    &&& (plan is Empty <==> interruption is None)
    &&& (plan is SettleFirst <==> interruption is Some && first is None)
    &&& (plan matches OwnerStopLogs::SettleFirst { turn, interrupted }
        ==> interruption == Some((turn, interrupted)))
    &&& (plan is Publish <==> interruption is Some && first is Some)
    &&& (plan matches OwnerStopLogs::Publish(logs) ==>
        (interruption matches Some((_, log)) && {
            &&& (first == Some(None) ==> logs@ == seq![log])
            &&& (first matches Some(Some(message)) ==> logs@ == seq![log, message])
        }))
}

pub open spec fn stop_acknowledgement_step_rule<T>(
    stop: Option<T>, kept: Option<bool>, conversation: Option<Option<(&str, &str)>>,
    step: StopAcknowledgementStep<'_, T>,
) -> bool {
    let answered = stop is Some && (kept matches Some(answer) && answer);
    let nonblank = conversation matches Some(Some((_, trimmed))) && trimmed@.len() > 0;
    &&& (step is CheckReceipt <==> stop is Some && kept is None)
    &&& (step matches StopAcknowledgementStep::CheckReceipt(receipt) ==> stop == Some(receipt))
    &&& (step is ReadConversation <==> answered && conversation is None)
    &&& (step is Retain <==> answered && nonblank)
    &&& (step matches StopAcknowledgementStep::Retain(id)
        ==> (conversation matches Some(Some((original, _))) && id@ == original@))
    &&& (step is Refuse <==> stop is None || (kept matches Some(answer) && !answer)
        || answered && conversation is Some && !nonblank)
}

pub open spec fn control_tracking_rule<'a, C, W, E>(
    coordinator: Option<&'a C>, observed: Option<Result<W, E>>, step: ControlTracking<'a, C, W>,
) -> bool {
    &&& (step is Untracked <==> coordinator is None)
    &&& (step is Track <==> coordinator is Some && observed is None)
    &&& (step matches ControlTracking::Track(owner) ==> coordinator == Some(owner))
    &&& (step is Tracked <==> coordinator is Some && (observed matches Some(Ok(_))))
    &&& (step matches ControlTracking::Tracked(watch) ==> observed == Some(Ok(watch)))
    &&& (step is Refused <==> coordinator is Some && (observed matches Some(Err(_))))
}

pub open spec fn restart_request_lease_rule(
    kind: MajorOpKind, phase: OpExecPhase, writer: u64, original: u64, valid: bool,
) -> bool {
    valid <==> kind is RestartAgent && phase is Executing && 0 < original <= writer
}

pub open spec fn claimed_restart_source_rule<'a, S>(
    status: AgentStatus, kind: MajorOpKind, source: Option<&'a S>,
    identity: Option<bool>, conversation: Option<&str>, predecessor: Option<bool>,
    step: ClaimedRestartSource<'a, S>,
) -> bool {
    let active = status is Restarting && kind is RestartAgent && source is Some;
    let accepted = active && (identity matches Some(matches) && matches);
    let nonblank = conversation matches Some(trimmed) && trimmed@.len() > 0;
    let eligible = accepted && nonblank;
    &&& (step is CheckIdentity <==> active && identity is None)
    &&& (step is ReadConversation <==> accepted && conversation is None)
    &&& (step is CheckPredecessor <==> eligible && predecessor is None)
    &&& (step is Confirmed <==> eligible && (predecessor matches Some(matches) && matches))
    &&& (step is Refuse <==> !active
        || (identity matches Some(matches) && !matches)
        || accepted && conversation is Some && !nonblank
        || eligible && (predecessor matches Some(matches) && !matches))
    &&& (step matches ClaimedRestartSource::CheckIdentity(value) ==> source == Some(value))
    &&& (step matches ClaimedRestartSource::CheckPredecessor(value) ==> source == Some(value))
    &&& (step matches ClaimedRestartSource::Confirmed(value) ==> source == Some(value))
}

pub open spec fn claimed_restart_work_rule<'a, R, A, S, O>(
    status: AgentStatus, stop: Option<&R>, facts: &ClaimedRestartObservations<'a, A, S, O>,
    step: ClaimedRestartWork<'a, A, S, O>,
) -> bool {
    let running = status is Restarting && stop is None;
    let accepted = running && (facts.acceptance matches Some(Some(_)));
    let held = accepted && (facts.lease matches Some(Some(_)));
    let qualified = held && (facts.source matches Some(Some(_)));
    let decoded = qualified && facts.open is Some;
    &&& (step is Conflict <==> !running)
    &&& (step is DecodeAcceptance <==> running && facts.acceptance is None)
    &&& (step is DecodeLease <==> accepted && facts.lease is None)
    &&& (step is QualifySource <==> held && facts.source is None)
    &&& (step is DecodeOpen <==> qualified && facts.open is None)
    &&& (step is CheckLedger <==> decoded && facts.ledger is None)
    &&& (step is Confirmed <==> decoded && (facts.ledger matches Some(answer) && answer))
    &&& (step is Corrupt <==> running && facts.acceptance == Some(None)
        || accepted && facts.lease == Some(None) || held && facts.source == Some(None)
        || decoded && (facts.ledger matches Some(answer) && !answer))
    &&& (step matches ClaimedRestartWork::DecodeLease(acceptance)
        ==> facts.acceptance == Some(Some(acceptance)))
    &&& (step matches ClaimedRestartWork::QualifySource(acceptance, lease)
        ==> facts.acceptance == Some(Some(acceptance)) && facts.lease == Some(Some(lease)))
    &&& (step matches ClaimedRestartWork::DecodeOpen(source) ==> facts.source == Some(Some(source)))
    &&& (step matches ClaimedRestartWork::CheckLedger(acceptance, source, open)
        ==> facts.acceptance == Some(Some(acceptance)) && facts.source == Some(Some(source)) && facts.open == Some(open))
    &&& (step matches ClaimedRestartWork::Confirmed(acceptance, lease, open)
        ==> facts.acceptance == Some(Some(acceptance)) && facts.lease == Some(Some(lease)) && facts.open == Some(open))
}

}
