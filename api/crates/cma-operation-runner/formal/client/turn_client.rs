use cma_operation_runner::fenced_timeout::turn_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_turn_claim_window(now: Option<u64>, lease: Option<u64>, deadline: Option<u64>) {
    let window = turn_claim_window(now, lease, deadline);
    let fresh = turn_claim_window(Some(100), Some(110), Some(105));
    let earlier = turn_claim_window(Some(100), Some(110), Some(103));
    let longer = turn_claim_window(Some(100), Some(110), Some(140));
    let equal = turn_claim_window(Some(105), Some(115), Some(105));
    let tie = turn_claim_window(Some(100), Some(105), Some(105));
    let ghost exact = (window is Expired <==> now is Some && deadline is Some
        && now.unwrap() >= deadline.unwrap())
        && (window is QueueDeadline <==> deadline is Some && lease is Some
            && lease.unwrap() >= deadline.unwrap() && (now is None || now.unwrap() < deadline.unwrap()))
        && fresh is QueueDeadline && earlier is QueueDeadline && longer is LeaseDeadline
        && equal is Expired && tie is QueueDeadline;
    assert(exact); // checks turn_claim_window_result with turn_client::check_turn_claim_window in fenced_timeout::turn::claim_preserves_stored_deadlines_and_refuses_equality
}

pub fn check_turn_binding(
    binding: ControlBinding<'_>, control: ControlRecord<'_>, source: SourceRecord<'_>,
) {
    let valid = turn_binding_matches(binding, control, source);
    proof {
        reveal_strlit("i");
        reveal_strlit("m");
        reveal_strlit("a");
        reveal_strlit("b");
    }
    let b = ControlBinding { command: "i", response_command: "m", response: "r", turn: 5 };
    let c = ControlRecord {
        command: "i", agent: "a", owner: TurnOwner::Person("a"), response: None, target: Some(5), dispatched_turn: None,
    };
    let s = SourceRecord {
        command: "m", agent: "a", owner: TurnOwner::Person("a"), response: Some("r"), message: true, dispatched_turn: Some(5),
    };
    let accepted = turn_binding_matches(b, c, s);
    let foreign = turn_binding_matches(b, c, SourceRecord { agent: "b", ..s });
    let foreign_owner = turn_binding_matches(b, c, SourceRecord { owner: TurnOwner::Person("b"), ..s });
    let other_kind = turn_binding_matches(b, c, SourceRecord { owner: TurnOwner::Organization("a"), ..s });
    let wrong = turn_binding_matches(b, c, SourceRecord { dispatched_turn: Some(6), ..s });
    let ghost exact = (valid ==> (match control.owner {
        TurnOwner::Person(id) => source.owner matches TurnOwner::Person(other) && id@ == other@,
        TurnOwner::Organization(id) => source.owner matches TurnOwner::Organization(other) && id@ == other@,
    }) && source.agent@ == control.agent@ && source.message
        && source.dispatched_turn == Some(binding.turn)
        && control.target == source.dispatched_turn && control.response is None
        && source.command@ != control.command@
        && (source.response matches Some(id) && id@ == binding.response@))
        && accepted && !foreign && !foreign_owner && !other_kind && !wrong;
    assert(exact); // checks turn_binding_result with turn_client::check_turn_binding in fenced_timeout::turn::retained_control_binds_one_message_and_turn
}

pub fn check_turn_send(dispatch: TurnDispatch<'_>, snapshot: TurnSnapshot<'_>) {
    let allowed = turn_send_allowed(dispatch, snapshot);
    let target = TurnDispatch { agent: "a", conversation: "c", generation: 2, turn: 3, operation: 8 };
    let row = TurnSnapshot {
        agent: "a", conversation: Some("c"), generation: Some(2), turn: Some(3),
        stop_requested: false, agent_live: true, capturing: false, parent_active: true,
        operation: Some(ObservedOperation { sequence: 8, turn: 3, generation: 2, dispatch_fenced: true }),
    };
    let accepted = turn_send_allowed(target, row);
    let stale = turn_send_allowed(target, TurnSnapshot { generation: Some(1), ..row });
    let missing = turn_send_allowed(target, TurnSnapshot { operation: None, ..row });
    let ghost exact = (allowed ==> snapshot.agent@ == dispatch.agent@
        && snapshot.generation == Some(dispatch.generation)
        && snapshot.turn == Some(dispatch.turn)
        && (snapshot.conversation matches Some(c) && c@ == dispatch.conversation@)
        && (snapshot.operation matches Some(op) && op.sequence == dispatch.operation
            && op.turn == dispatch.turn && op.generation == dispatch.generation && op.dispatch_fenced))
        && accepted && !stale && !missing;
    assert(exact); // checks turn_send_result with turn_client::check_turn_send in fenced_timeout::turn::cancel_requires_the_exact_live_conversation
}

pub fn check_turn_bind(proposed: ProposedBind<'_>) {
    let selected = turn_bind(proposed);
    let item = ProposedBind {
        last_sequence: 7, mutation_generation: 2, appended_at: "t", fenced_at: "t",
        current_turn: Some(3), next_turn: Some(3), target: Some(3),
        operation: ObservedOperation { sequence: 8, turn: 3, generation: 2, dispatch_fenced: true },
        starts_turn: false,
    };
    let accepted = turn_bind(item);
    let conflict = turn_bind(ProposedBind { starts_turn: true, ..item });
    let wrong = turn_bind(ProposedBind { current_turn: Some(2), ..item });
    let stale = turn_bind(ProposedBind { mutation_generation: 3, current_turn: Some(2), ..item });
    let overflow = turn_bind(ProposedBind { last_sequence: u64::MAX, mutation_generation: 3, ..item });
    let ghost exact = (selected is Bind ==> proposed.current_turn == Some(proposed.operation.turn)
        && proposed.target == proposed.current_turn && proposed.next_turn == proposed.current_turn
        && proposed.operation.generation == proposed.mutation_generation
        && proposed.operation.sequence as int == proposed.last_sequence as int + 1
        && proposed.appended_at@ == proposed.fenced_at@ && !proposed.starts_turn
        && proposed.operation.dispatch_fenced)
        && accepted is Bind && conflict is Conflict && wrong is WrongTurn
        && stale is WrongGeneration && overflow is Corrupt;
    assert(exact); // checks turn_bind_result with turn_client::check_turn_bind in fenced_timeout::turn::bind_checks_generation_before_the_turn_and_never_starts_one
}

pub fn check_turn_settlement(read: TurnReadback<'_>, attempt: TurnAttempt<u64>) {
    let selected = turn_settlement(read, attempt);
    let claim = TurnClaim { agent: "a", command: "i", holder: "h", fence: 3 };
    let observed = TurnReadback {
        same_receipt: true, expected_key: "k", key: "k", expected_turn: Some(2), turn: Some(2), terminal: false,
        dispatch: None, claim: Some(claim), lease: Some((claim, Some(105))),
        clock: Some(TurnClock { now: Some(105), deadline: Some(105) }), unchanged_record: true, queued: true, interrupt: true,
    };
    let no_clock = turn_settlement(TurnReadback { clock: None, ..observed }, TurnAttempt::<u64>::Retry);
    let corrupt = turn_settlement(TurnReadback { same_receipt: false, terminal: true, clock: None, ..observed }, TurnAttempt::<u64>::Retry);
    let timeout = turn_settlement(observed, TurnAttempt::<u64>::Retry);
    let ordinary = turn_settlement(TurnReadback { interrupt: false, ..observed }, TurnAttempt::<u64>::Retry);
    let newer = TurnClaim { fence: 4, ..claim };
    let takeover = turn_settlement(TurnReadback { lease: Some((newer, Some(106))), ..observed }, TurnAttempt::<u64>::Retry);
    let lost = turn_settlement(TurnReadback { dispatch: Some(7), ..observed }, TurnAttempt::<u64>::Retry);
    let terminal = turn_settlement(TurnReadback { terminal: true, dispatch: Some(7), ..observed }, TurnAttempt::<u64>::Retry);
    let mismatch = turn_settlement(TurnReadback { turn: Some(3), ..observed }, TurnAttempt::<u64>::Retry);
    let held = TurnReadback { lease: Some((claim, Some(106))), ..observed };
    let claimed_timeout = turn_settlement(held, TurnAttempt::<u64>::Retry);
    let live = TurnReadback {
        clock: Some(TurnClock { now: Some(105), deadline: Some(110) }), ..held
    };
    let release = turn_settlement(live, TurnAttempt::<u64>::Retry);
    let attachment = turn_settlement(live, TurnAttempt::<u64>::RetryAttachment);
    let rejected = turn_settlement(live, TurnAttempt::Reject(37u64));
    let inline = TurnReadback { claim: None, lease: None, ..live };
    let wait = turn_settlement(inline, TurnAttempt::<u64>::Retry);
    let superseded = turn_settlement(TurnReadback { unchanged_record: false, ..inline }, TurnAttempt::<u64>::Retry);
    let unclaimed = turn_settlement(inline, TurnAttempt::Reject(41u64));
    let ghost exact = (read.same_receipt && read.key@ == read.expected_key@ && read.turn == read.expected_turn
        && read.dispatch is Some ==> (selected is Terminal <==> read.terminal)
            && (selected is Reconcile <==> !read.terminal))
        && (selected is Release || selected is ReleaseForAttachment ==> read.dispatch is None
            && (read.claim matches Some(claim) && read.lease matches Some((held, Some(end)))
            && claim.holder@ == held.holder@ && claim.fence == held.fence
            && claim.agent@ == held.agent@ && claim.command@ == held.command@
            && (read.clock matches Some(clock) && clock.now matches Some(now) && now < end)))
        && no_clock is ReadClock && corrupt is Corrupt && timeout is TimeoutUnclaimed && takeover is StaleClaim && lost is Reconcile
        && terminal is Terminal && mismatch is Corrupt && ordinary is StaleClaim
        && claimed_timeout is TimeoutClaimed && release is Release && attachment is ReleaseForAttachment
        && wait is Wait && superseded is Superseded
        && (rejected matches TurnSettlement::RejectClaimed(code) && code == 37)
        && (unclaimed matches TurnSettlement::RejectUnclaimed(code) && code == 41);
    assert(exact); // checks turn_settlement_result with turn_client::check_turn_settlement in fenced_timeout::turn::lost_reply_and_takeover_preserve_dispatch_and_custody
}

pub fn check_turn_renewal(old: Option<u64>, next: Option<u64>, revision: u64) {
    let selected = turn_renewal(old, next, revision);
    let equal = turn_renewal(Some(105), Some(105), 7);
    let stale = turn_renewal(Some(105), Some(104), u64::MAX);
    let overflow = turn_renewal(Some(105), Some(106), u64::MAX);
    let ghost exact = (selected is Invalid <==> old is Some && (next is None || next.unwrap() < old.unwrap()))
        && (selected matches Renewal::Extend(n) ==> n as int == revision as int + 1)
        && (equal matches Renewal::Extend(n) && n == 8) && stale is Invalid && overflow is Corrupt;
    assert(exact); // checks turn_renewal_result with turn_client::check_turn_renewal in fenced_timeout::turn::renewal_never_shortens_a_claim
}

pub fn check_turn_selection(observed: Option<SelectedCommand<'_>>, selected: SelectedCommand<'_>) {
    let allowed = turn_selection(observed, selected);
    let item = SelectedCommand { id: "i", revision: 4 };
    let current = turn_selection(Some(item), item);
    let stale = turn_selection(Some(SelectedCommand { id: "i", revision: 3 }), item);
    let first = turn_selection(None, item);
    let ghost exact = (allowed == match observed {
        None => true,
        Some(prior) => selected.id@ == prior.id@ && selected.revision == prior.revision,
    }) && current && !stale && first;
    assert(exact); // checks turn_selection_result with turn_client::check_turn_selection in fenced_timeout::turn::observed_claim_cannot_take_a_successor
}

pub fn check_turn_claim_receipt(expected: ExpectedClaim<'_>, observed: ClaimedTurn<'_>, same: bool) {
    let selected = turn_claim_receipt(expected, observed, same, Some(TurnClock { now: Some(4), deadline: Some(5) }));
    let claim = ExpectedClaim { agent: "a", holder: "h", key: "x", turn: Some(2), revision: 6 };
    let receipt = ClaimedTurn {
        agent: "a", holder: "h", key: "x", turn: Some(2), revision: 7, dispatched: false,
        lease_until: Some(5),
    };
    let sample = turn_claim_receipt(claim, receipt, true, None);
    let drive = turn_claim_receipt(claim, receipt, true, Some(TurnClock { now: Some(4), deadline: Some(5) }));
    let expired = turn_claim_receipt(claim, receipt, true, Some(TurnClock { now: Some(5), deadline: Some(5) }));
    let stale = turn_claim_receipt(claim, receipt, true, Some(TurnClock { now: Some(5), deadline: Some(6) }));
    let corrupt = turn_claim_receipt(claim, ClaimedTurn { revision: 6, ..receipt }, true, Some(TurnClock { now: Some(5), deadline: Some(5) }));
    let ghost exact = (selected is Drive ==> same && observed.lease_until is Some
        && observed.lease_until.unwrap() > 4 && observed.revision as int == expected.revision as int + 1
        && observed.agent@ == expected.agent@ && observed.holder@ == expected.holder@
        && observed.key@ == expected.key@ && observed.turn == expected.turn && !observed.dispatched)
        && sample is ReadClock && drive is Drive && expired is SettleTimeout && stale is Stale && corrupt is Corrupt;
    assert(exact); // checks turn_claim_receipt_result with turn_client::check_turn_claim_receipt in fenced_timeout::turn::claim_receipt_refuses_wrong_identity_before_deadline_equality
}

pub fn check_turn_inline(interrupt: bool, authority: bool, expiry: &str, deadline: &str, observed: InlineObservation) {
    let selected = turn_inline(interrupt, authority, expiry, deadline, observed);
    let first = turn_inline(true, true, deadline, deadline, InlineObservation::NoLaneRead);
    let lane = turn_inline(true, true, deadline, deadline, InlineObservation::Lane);
    let planned = turn_inline(true, true, deadline, deadline, InlineObservation::Planned);
    let claimed = turn_inline(true, true, deadline, deadline, InlineObservation::Claimed);
    let busy = turn_inline(true, true, deadline, deadline, InlineObservation::Busy);
    let absent = turn_inline(true, false, deadline, deadline, InlineObservation::Claimed);
    let ghost exact = (selected is Execute <==> observed is Claimed && interrupt && authority && expiry@ == deadline@)
        && (selected is Wait <==> observed is Busy && interrupt && authority && expiry@ == deadline@)
        && (selected is ReadLane ==> observed is NoLaneRead)
        && first is ReadLane && lane is Plan && planned is Predict
        && claimed is Execute && busy is Wait && absent is ClaimStored;
    assert(exact); // checks turn_inline_result with turn_client::check_turn_inline in fenced_timeout::turn::inline_prediction_requires_authority_and_exact_deadline
}

pub fn check_turn_missed(read: MissedClaim) {
    let step = turn_missed_claim(read);
    let base = MissedClaim {
        unchanged: true,
        followup: Some(FollowupTarget { active_parent: true, ready_agent: true, blocking_interrupt: true }),
        recovery: None, ready_append: None, interrupt: true, next_check: None,
    };
    let changed = turn_missed_claim(MissedClaim { unchanged: false, ..base });
    let ask = turn_missed_claim(base);
    let retired = turn_missed_claim(MissedClaim { recovery: Some(true), ..base });
    let follow = MissedClaim { recovery: Some(false), ..base };
    let wait = turn_missed_claim(MissedClaim {
        ready_append: Some(AppendWait { operation: true, timeout: true, message: true }), ..follow
    });
    let clock = turn_missed_claim(follow);
    let due = turn_missed_claim(MissedClaim {
        next_check: Some(TurnClock { now: Some(5), deadline: Some(5) }), ..follow
    });
    let ghost exact = (step is Changed <==> !read.unchanged)
        && (step is ReadClock ==> read.interrupt && read.ready_append is None && read.next_check is None)
        && (step is Retired ==> read.recovery == Some(true) && read.unchanged)
        && changed is Changed && ask is ReadRecovery && retired is Retired
        && wait is PreviousOperation && clock is ReadClock && due is RecheckControl;
    assert(exact); // checks turn_missed_result with turn_client::check_turn_missed in fenced_timeout::turn::a_missed_claim_recovers_before_sampling_the_next_check
}

pub fn check_turn_memory_scan(held: bool, startup: bool, holds: bool, message: bool, ready: Option<bool>) {
    let result = turn_memory_scan(held, startup, holds, message, ready);
    let first = turn_memory_scan(false, false, false, true, None);
    let held_message = turn_memory_scan(true, false, false, true, Some(true));
    let control = turn_memory_scan(true, false, false, false, Some(true));
    let pending = turn_memory_scan(false, true, false, false, Some(true));
    let skip = turn_memory_scan(true, false, false, false, Some(false));
    let newly_held = turn_memory_scan(false, false, true, false, Some(false));
    let ghost exact = (result is Hold <==> startup || (message && (held || holds)))
        && (result is Select ==> ready == Some(true) && !startup && (!message || (!held && !holds)))
        && (result is Skip ==> !held && !holds)
        && first is Readiness && held_message is Hold && control is Select && pending is Hold
        && skip is SkipWithHold && newly_held is SkipWithHold;
    assert(exact); // checks turn_memory_scan_result with turn_client::check_turn_memory_scan in fenced_timeout::turn::memory_holds_messages_while_selecting_controls
}

pub fn check_turn_answer(pending: &[Option<&str>], requested: &str) {
    let step = turn_answer(pending, requested);
    let single_rows = [Some(requested)];
    let multiple_rows = [None, Some(requested), Some(requested)];
    let absent_rows = [None];
    let single = turn_answer(&single_rows, requested);
    let multiple = turn_answer(&multiple_rows, requested);
    let absent = turn_answer(&absent_rows, requested);
    proof {
        assert(turn_approval_at(single_rows@, requested, 0));
        assert(turn_approval_at(multiple_rows@, requested, 1));
    }
    let ghost exact = (step matches ApprovalAnswer::Resume(i) ==> pending.len() == 1 && i == 0)
        && (step matches ApprovalAnswer::KeepWaiting(i) ==> pending.len() > 1 && i < pending.len())
        && (single matches ApprovalAnswer::Resume(i) && i == 0)
        && (multiple matches ApprovalAnswer::KeepWaiting(i) && i == 1)
        && absent is Missing;
    assert(exact); // checks turn_answer_result with turn_client::check_turn_answer in fenced_timeout::turn::approval_answer_uses_first_pending_request_without_a_wait_timer
}

pub fn check_turn_approval_rollback(answer: bool, working: bool, waiting: bool, active: Option<u64>, turn: u64) {
    let step = turn_approval_rollback(answer, working, waiting, active, turn);
    let restore = turn_approval_rollback(true, true, false, Some(7), 7);
    let request = turn_approval_rollback(true, false, true, Some(7), 7);
    let cancel = turn_approval_rollback(false, true, false, Some(7), 7);
    let moved = turn_approval_rollback(true, true, false, Some(8), 7);
    let ghost exact = (step is RestoreRequestAndStatus <==> answer && working && active == Some(turn))
        && (active != Some(turn) ==> step is None)
        && restore is RestoreRequestAndStatus && request is RestoreRequest
        && cancel is RestoreStatus && moved is None;
    assert(exact); // checks turn_approval_rollback_result with turn_client::check_turn_approval_rollback in fenced_timeout::turn::prewrite_rollback_restores_only_the_same_active_turn
}

pub fn check_turn_renew_step(remaining: u128, maximum: u128, reply: Option<RenewReply>) {
    let step = turn_renew_step(remaining, maximum, reply);
    let at_cutoff = turn_renew_step(0, 5, None);
    let capped = turn_renew_step(2, 5, None);
    let failed = turn_renew_step(2, 5, Some(RenewReply::Refused));
    let timeout = turn_renew_step(2, 5, Some(RenewReply::TimedOut));
    let ghost exact = (step is Stop <==> remaining == 0 && reply is None)
        && (step matches RenewStep::Attempt(n) ==> reply is None && 0 < remaining && n <= remaining && n <= maximum)
        && at_cutoff is Stop && (capped matches RenewStep::Attempt(n) && n == 2)
        && failed is ClaimLost && timeout is ReadFailureTime;
    assert(exact); // checks turn_renew_step_result with turn_client::check_turn_renew_step in fenced_timeout::turn::renewal_stops_at_the_confirmed_cutoff
}

pub fn check_turn_renew_retry(remaining: u128, interval: u128, failures: u32) {
    let step = turn_renew_retry(remaining, interval, failures);
    let stopped = turn_renew_retry(0, 7, u32::MAX);
    let wait = turn_renew_retry(3, 7, 2);
    let ghost exact = (step matches RenewRetry::Wait { failures: next, nanos } ==> nanos <= remaining && nanos <= interval
        && (next as int == failures as int + 1 || next == u32::MAX))
        && (stopped matches RenewRetry::Stop(n) && n == u32::MAX)
        && (wait matches RenewRetry::Wait { failures: n, nanos } && n == 3 && nanos == 3);
    assert(exact); // checks turn_renew_retry_result with turn_client::check_turn_renew_retry in fenced_timeout::turn::renewal_retry_cannot_extend_old_custody
}


pub fn check_turn_issued(
    requested: &str, observed: &str, stopping: bool, target: Option<u64>, active: Option<u64>,
) {
    let issued = turn_issued_target(requested, observed, stopping, target, active);
    let absent = turn_issued_target(requested, requested, false, None, None);
    let stopped = turn_issued_target(requested, requested, true, Some(9), Some(9));
    let live = turn_issued_target(requested, requested, false, Some(9), Some(9));
    let ghost exact = (issued ==> observed@ == requested@ && target is Some
        && target == active && !stopping) && !absent && !stopped && live;
    assert(exact); // checks turn_issued_result with turn_client::check_turn_issued in fenced_timeout::turn::issued_interrupt_requires_the_original_active_turn
}

pub fn check_turn_bind_retry(conflict: bool, admitted: bool, clock: Option<TurnClock>) {
    let step = turn_bind_retry(conflict, admitted, clock);
    let on_time = turn_bind_retry(true, true, Some(TurnClock { now: Some(4), deadline: Some(5) }));
    let equal = turn_bind_retry(true, true, Some(TurnClock { now: Some(5), deadline: Some(5) }));
    let other = turn_bind_retry(false, true, None);
    let pending = turn_bind_retry(true, true, None);
    let direct = turn_bind_retry(true, false, None);
    let ghost exact = (step is ReadClock <==> conflict && admitted && clock is None)
        && (step is Refresh ==> conflict && (!admitted || clock is Some))
        && on_time is Refresh && equal is ReturnError && other is ReturnError
        && pending is ReadClock && direct is Refresh;
    assert(exact); // checks turn_bind_retry_result with turn_client::check_turn_bind_retry in fenced_timeout::turn::only_admitted_bind_conflicts_sample_the_original_deadline
}

pub fn check_turn_readiness(probe: ReadinessProbe) {
    let allowed = turn_readiness(probe);
    let source = turn_readiness(ReadinessProbe::Envelope { continuation: false, guarded: true });
    let continuation = turn_readiness(ReadinessProbe::Envelope { continuation: true, guarded: false });
    let target = turn_readiness(ReadinessProbe::Target { interactive: false, interrupt: true });
    let shared = turn_readiness(ReadinessProbe::Pin { target: true, unique: false });
    let missing = turn_readiness(ReadinessProbe::Pin { target: false, unique: true });
    let startup = turn_readiness(ReadinessProbe::Append { ordinary: true, startup: true });
    let stopped = turn_readiness(ReadinessProbe::ReadyAppend { ready: true, active: false });
    let ghost exact = (allowed ==> match probe {
        ReadinessProbe::Interrupt { interrupt } => interrupt,
        ReadinessProbe::Envelope { continuation, guarded } => !guarded && !continuation,
        ReadinessProbe::Target { interactive, interrupt } => interrupt || interactive,
        ReadinessProbe::Pin { target, unique } => target && unique,
        ReadinessProbe::Append { ordinary, startup } => ordinary && !startup,
        ReadinessProbe::ReadyAppend { ready, active } => ready && active,
    }) && !source && !continuation && target && !shared && !missing && !startup && !stopped;
    assert(exact); // checks turn_readiness_result with turn_client::check_turn_readiness in fenced_timeout::turn::readiness_excludes_guarded_sources_and_shared_interrupt_pins
}

pub fn check_turn_input(observed: InputObservation) {
    let step = turn_input_guard(observed);
    let retry = turn_input_guard(InputObservation::Failure { continuation: true, unavailable: true });
    let refused = turn_input_guard(InputObservation::Failure { continuation: false, unavailable: true });
    let missing = turn_input_guard(InputObservation::Snapshot(None));
    let stale = turn_input_guard(InputObservation::Fence(false));
    let current = turn_input_guard(InputObservation::Fence(true));
    let ghost exact = (step is Send <==> (observed matches InputObservation::Fence(valid) && valid))
        && (step is CheckFence <==> (observed matches InputObservation::Snapshot(Some(valid)) && valid))
        && retry is Unavailable && refused is Refuse && missing is Refuse && stale is Refuse && current is Send;
    assert(exact); // checks turn_input_result with turn_client::check_turn_input in fenced_timeout::turn::guard_rechecks_authority_after_the_exact_snapshot
}


pub fn check_turn_bind_gate(gate: BindGate<'_>) {
    let step = turn_bind_gate(gate);
    let missing = turn_bind_gate(BindGate::Claim { needs_execution: true, execution: false, claimed: false });
    let corrupt = turn_bind_gate(BindGate::Lane {
        same_lease: true, order: 3, last_order: 2, execution: true, trigger: true,
    });
    let selected = turn_bind_gate(BindGate::Lane {
        same_lease: true, order: 2, last_order: 2, execution: true, trigger: true,
    });
    let foreign = turn_bind_gate(BindGate::Personal {
        first: false, channel_actor: false, channel_source: false, owner: TurnOwner::Organization("a"), subject: "a",
    });
    let expired = turn_bind_gate(BindGate::Queue {
        guarded: true, before_restart: false, restarting: false, queued: true, dispatched: false,
        expired: true, agent: "a", proposed: "a", command: "a", stopping: true, blocked: true,
    });
    let ghost exact = (step is InspectOperation ==> (gate matches BindGate::Queue {
        guarded, before_restart, restarting, queued, dispatched, expired,
        agent, proposed, command, stopping, blocked,
    } && guarded && !before_restart && !restarting && queued && !dispatched && !expired
        && agent@ == proposed@ && agent@ == command@ && !stopping && !blocked))
        && missing is Authorization && corrupt is Corrupt && selected is Execution
        && foreign is Conflict && expired is Expired;
    assert(exact); // checks turn_bind_gate_result with turn_client::check_turn_bind_gate in fenced_timeout::turn::bind_preserves_authority_custody_and_expiry_order
}

pub fn check_turn_bind_write(evidence: BindEvidence<'_>) {
    let step = turn_bind_write(evidence);
    let operation = ObservedOperation { sequence: 8, turn: 3, generation: 2, dispatch_fenced: true };
    let log = turn_bind_write(BindEvidence::Header {
        last: 7, generation: 2, operation, fenced_at: "at", appended_at: "at",
        active: Some(3), first_log: false,
    });
    let stale = turn_bind_write(BindEvidence::Header {
        last: 7, generation: 1, operation, fenced_at: "at", appended_at: "at",
        active: Some(3), first_log: false,
    });
    let task = turn_bind_write(BindEvidence::Task { matches: false });
    let bad = turn_bind_write(BindEvidence::Payload {
        intent: true, text: true, metadata: false, revision: u64::MAX,
    });
    let good = turn_bind_write(BindEvidence::Payload {
        intent: true, text: true, metadata: true, revision: 9,
    });
    let ghost exact = (step matches BindWrite::Write(next) ==> (evidence matches BindEvidence::Payload {
        intent, text, metadata, revision,
    } && intent && text && metadata && next as int == revision as int + 1))
        && log is Conflict && stale is WrongGeneration && task is Conflict && bad is Conflict
        && (good matches BindWrite::Write(n) && n == 10);
    assert(exact); // checks turn_bind_write_result with turn_client::check_turn_bind_write in fenced_timeout::turn::bind_requires_the_first_log_and_exact_payload_before_revision
}

pub fn check_turn_drive(observed: DriveObservation<u64>) {
    let step = turn_drive(observed);
    let exhausted = turn_drive(DriveObservation::<u64>::Start { remaining: 0 });
    let live = turn_drive(DriveObservation::<u64>::Start { remaining: 1 });
    let tied = turn_drive(DriveObservation::Poll { renewal_ended: true, attempt: DriveAttempt::Completed(7u64) });
    let renewal = turn_drive(DriveObservation::<u64>::Poll { renewal_ended: true, attempt: DriveAttempt::Unobserved });
    let timeout = turn_drive(DriveObservation::<u64>::Poll { renewal_ended: false, attempt: DriveAttempt::TimedOut });
    let result = turn_drive(DriveObservation::Poll { renewal_ended: false, attempt: DriveAttempt::Completed(7u64) });
    let ghost relation = match observed {
        DriveObservation::Start { remaining } =>
            (step is Abort && remaining == 0) || (step is Execute && remaining > 0),
        DriveObservation::Poll { renewal_ended, attempt } =>
            (step is Retry && (renewal_ended || !(attempt is Completed)))
                || (attempt matches DriveAttempt::Completed(value) && !renewal_ended
                    && step == DriveStep::Settle(value)),
    };
    let ghost exact = relation && exhausted is Abort && live is Execute && tied is Retry
        && renewal is Retry && timeout is Retry && result == DriveStep::Settle(7);
    assert(exact); // checks turn_drive_result with turn_client::check_turn_drive in fenced_timeout::turn::drive_stops_at_cutoff_and_prioritizes_renewal_loss
}

pub fn check_turn_bind_input(input: BindInput) {
    let step = turn_bind_input(input);
    let busy = turn_bind_input(BindInput::Message {
        ready: true, has_turn: true, undelivered: false, first_permits: Some(true), targeted: false,
        sequence: u64::MAX, turn: 9, after: None, latest: None, second_log: Some(true), metadata: false,
    });
    let stale = turn_bind_input(BindInput::Message {
        ready: true, has_turn: false, undelivered: false, first_permits: Some(true), targeted: false,
        sequence: 8, turn: 9, after: Some(3), latest: Some(4), second_log: Some(true), metadata: false,
    });
    let missing = turn_bind_input(BindInput::Answer { resolved: false });
    let bad = turn_bind_input(BindInput::Text { converted: false });
    let ghost exact = (step is Message || step is MessageWithMetadata ==> (input matches BindInput::Message {
        ready, has_turn, undelivered, first_permits, targeted, sequence, turn,
        after, latest, second_log, metadata,
    } && ready && !has_turn && !undelivered && (first_permits matches Some(allowed) && allowed) && !targeted
        && turn as int == sequence as int + 1 && (second_log matches Some(log) && log) && (after is None || after == latest)
        && (step is MessageWithMetadata <==> metadata)))
        && busy is Conflict && stale is Conflict && missing is Conflict && bad is NotAdmissible;
    assert(exact); // checks turn_bind_input_result with turn_client::check_turn_bind_input in fenced_timeout::turn::binding_requires_a_vacant_turn_and_the_expected_log
}

pub fn check_turn_memory_work(work: MemoryWork) {
    let step = turn_memory_work(work);
    let busy = turn_memory_work(MemoryWork::Lane { live: Some(true) });
    let stale = turn_memory_work(MemoryWork::Mutation { same_lease: false });
    let overflow = turn_memory_work(MemoryWork::Release { revision: u64::MAX });
    let startup = turn_memory_work(MemoryWork::Refuse { startup: true });
    let terminal = turn_memory_work(MemoryWork::Readback { dispatched: true, terminal: true });
    let retry = turn_memory_work(MemoryWork::RetryAuthority { deferred: true });
    let unchanged = turn_memory_work(MemoryWork::Evidence { changed: false });
    let ghost exact = (step is Publish ==> (work matches MemoryWork::Evidence { changed } && changed))
        && (step is Fold ==> (work matches MemoryWork::Readback { dispatched, terminal }
            && dispatched && !terminal))
        && busy is Skip && stale is Corrupt && overflow is Corrupt && startup is Stale
        && terminal is Return && retry is VerifyRetry && unchanged is Return;
    assert(exact); // checks turn_memory_work_result with turn_client::check_turn_memory_work in fenced_timeout::turn::memory_reconciles_only_retained_work_and_publishes_changes_once
}

pub fn check_turn_refusal(facts: RefusalFacts) {
    let step = turn_refusal(facts);
    let held = turn_refusal(RefusalFacts::Unclaimed {
        valid_clock: true, expected: 3, revision: 3, queued: true, dispatched: false, live: true,
    });
    let invalid = turn_refusal(RefusalFacts::Unclaimed {
        valid_clock: false, expected: 3, revision: 4, queued: true, dispatched: false, live: true,
    });
    let premature = turn_refusal(RefusalFacts::Record {
        timeout: true, expired: false, revision: u64::MAX, precise: false, legacy_differs: false,
    });
    let precise = turn_refusal(RefusalFacts::Record {
        timeout: false, expired: false, revision: 3, precise: true, legacy_differs: true,
    });
    let ghost exact = (step matches RefusalStep::Write { revision, precise, warn } ==>
        (facts matches RefusalFacts::Record { timeout, expired, revision: prior, precise: keep, legacy_differs }
        && (!timeout || expired) && revision as int == prior as int + 1 && precise == keep && warn == legacy_differs))
        && held is Stale && invalid is Invalid && premature is Invalid
        && (precise matches RefusalStep::Write { revision, precise, warn } && revision == 4 && precise && warn);
    assert(exact); // checks turn_refusal_result with turn_client::check_turn_refusal in fenced_timeout::turn::refusal_preserves_claim_custody_and_the_original_failure
}

pub fn check_turn_evidence(facts: FoldEvidence<'_>) {
    let step = turn_evidence(facts);
    let lost = turn_evidence(FoldEvidence::Snapshot {
        agent: "a", claimed_agent: "a", last: 9, cursor: 9, fence_seen: true, turn_seen: true,
        same_dispatch: true, previous: Some(8), closed_approval: false, live: true,
        generation: Some(2), dispatched_generation: 1, terminal: false, message: true, active: None, turn: 3,
    });
    let wrong = turn_evidence(FoldEvidence::Approval {
        bound: true, command: "a", dispatched_command: "a", operation: 5, dispatched_operation: 6, waiting: true,
    });
    let foreign = turn_evidence(FoldEvidence::Release { terminal: true, delivered: true, same_claim: false });
    let retained = turn_evidence(FoldEvidence::Release { terminal: false, delivered: false, same_claim: true });
    let replay = turn_evidence(FoldEvidence::Publish { unchanged: true, revision: u64::MAX });
    let ghost exact = (step is ClearBoth ==> (facts matches FoldEvidence::Release {
        terminal, delivered, same_claim,
    } && same_claim && (terminal || delivered))) && lost is RuntimeLost && wrong is Continue
        && foreign is ClearCommand && retained is Retain && replay is Unchanged;
    assert(exact); // checks turn_evidence_result with turn_client::check_turn_evidence in fenced_timeout::turn::evidence_never_releases_a_successor_or_rewrites_a_replay
}

pub fn check_turn_delivery(
    previous: LedgerDelivery, next: LedgerDelivery, message: bool, trigger: bool,
    terminal: bool, pending: bool,
) {
    use LedgerDelivery::*;
    let step = turn_delivery(previous, next, message, trigger, terminal, pending);
    let backwards = turn_delivery(ExecutionObserved, WriteConfirmed, false, false, false, false);
    let ambiguous = turn_delivery(DispatchFenced, RecoveryRequired, true, true, false, false);
    let held = turn_delivery(RecoveryRequired, WriteConfirmed, true, true, false, true);
    let resolved = turn_delivery(RecoveryRequired, WriteConfirmed, true, true, false, false);
    let control = turn_delivery(DispatchFenced, WriteConfirmed, false, false, false, false);
    let ghost exact = (step is Complete ==> !message && (next is WriteConfirmed || next is ExecutionObserved))
        && (step is Resume ==> trigger && !terminal && !pending && message)
        && backwards is Corrupt && ambiguous is Wait && held is Keep && resolved is Resume && control is Complete;
    assert(exact); // checks turn_delivery_result with turn_client::check_turn_delivery in fenced_timeout::turn::delivery_keeps_ambiguity_and_approval_distinct_from_completion
}

pub fn check_turn_finish(
    previous: FinishStatus, next: FinishStatus, retained: Option<FinishFailure>, incoming: Option<FinishFailure>,
) {
    use FinishStatus::*;
    let step = turn_finish(previous, next, retained, incoming);
    let loss = Some(FinishFailure::RuntimeLost);
    let old = turn_finish(Failed, Cancelled, loss, None);
    let new = turn_finish(Cancelled, Failed, None, loss);
    let conflict = turn_finish(Cancelled, Failed, None, Some(FinishFailure::Other));
    let preserved = turn_finish(Failed, Failed, Some(FinishFailure::Other), loss);
    let ghost exact = (step is Keep ==> previous is Failed && next is Cancelled && retained == loss)
        && (step is Apply ==> retained is None && (!(previous is Completed || previous is Failed || previous is Cancelled)
            || previous == next || (previous is Cancelled && next is Failed && incoming == loss)))
        && old is Keep && new is Apply && conflict is Corrupt && preserved is RetainFailure;
    assert(exact); // checks turn_finish_result with turn_client::check_turn_finish in fenced_timeout::turn::runtime_loss_wins_over_interruption_in_both_orders
}

pub fn check_turn_lease(lane: Option<TurnLease<'_>>, command: Option<TurnLease<'_>>) {
    let equal = turn_lease_matches(lane, command);
    proof {
        reveal_strlit("at");
        reveal_strlit("ax");
    }
    let claim = TurnClaim { agent: "a", command: "i", holder: "h", fence: 3 };
    let held = TurnLease { claim, expires_at: "at" };
    let other = TurnLease { claim: TurnClaim { fence: 4, ..claim }, ..held };
    let changed = turn_lease_matches(Some(held), Some(other));
    let drift = turn_lease_matches(Some(held), Some(TurnLease { expires_at: "ax", ..held }));
    let missing = turn_lease_matches(Some(held), None);
    let original = turn_lease_matches(Some(held), Some(held));
    let ghost exact = (equal && lane is Some ==> command is Some
        && lane.unwrap().claim.fence == command.unwrap().claim.fence
        && lane.unwrap().expires_at@ == command.unwrap().expires_at@)
        && !changed && !drift && !missing && original;
    assert(exact); // checks turn_lease_result with turn_client::check_turn_lease in fenced_timeout::turn::lease_comparison_includes_all_identity_and_deadline_bytes
}

pub fn check_turn_log(log: BindLog<'_>) {
    let equal = turn_log_matches(log);
    let stamp = turn_log_matches(BindLog::Fence {
        sequence: 7, expected: 7, kind: "interrupt", expected_kind: "interrupt", fenced: false,
    });
    let missing = turn_log_matches(BindLog::Start {
        turn: 8, expected: 8, model: Some("model"), expected_model: "model",
        origin: None, expected_origin: "command:i",
    });
    let answer = turn_log_matches(BindLog::Answer {
        approval: "approval", expected: "approval", decision: "allow", expected_decision: "allow",
    });
    let ghost exact = (equal ==> match log {
        BindLog::Fence { sequence, expected, kind, expected_kind, fenced } =>
            fenced && sequence == expected && kind@ == expected_kind@,
        BindLog::Start { turn, expected, model, expected_model, origin, expected_origin } =>
            turn == expected && model is Some && model.unwrap()@ == expected_model@
                && origin is Some && origin.unwrap()@ == expected_origin@,
        BindLog::Answer { approval, expected, decision, expected_decision } =>
            approval@ == expected@ && decision@ == expected_decision@,
    }) && !stamp && !missing && answer;
    assert(exact); // checks turn_log_result with turn_client::check_turn_log in fenced_timeout::turn::log_binding_requires_the_exact_fence_origin_and_approval
}

pub fn check_turn_payload(payload: BindPayload<'_>) {
    let equal = turn_payload_matches(payload);
    proof {
        reveal_strlit("allow");
        reveal_strlit("deny");
        reveal_strlit("k");
        reveal_strlit("v");
        reveal_strlit("x");
    }
    let intent = IntentFields { kind: "answer", value: Some("id"), decision: Some("allow") };
    let different = turn_payload_matches(BindPayload::Intent {
        expected: intent, observed: IntentFields { decision: Some("deny"), ..intent },
    });
    let repeated = turn_payload_matches(BindPayload::Text { expected: Some("text"), observed: &["text", "text"] });
    let extra = turn_payload_matches(BindPayload::Metadata {
        expected: None, observed: &[MetadataFields { turn: 3, items: &[] }],
    });
    let row = MetadataFields { turn: 3, items: &[("k", "v")] };
    let original = turn_payload_matches(BindPayload::Metadata {
        expected: Some(row), observed: &[row],
    });
    let different_key = turn_payload_matches(BindPayload::Metadata {
        expected: Some(row), observed: &[MetadataFields { turn: 3, items: &[("x", "v")] }],
    });
    let different_value = turn_payload_matches(BindPayload::Metadata {
        expected: Some(row), observed: &[MetadataFields { turn: 3, items: &[("k", "x")] }],
    });
    proof {
        let other_key = MetadataFields { turn: 3, items: &[("x", "v")] };
        let other_value = MetadataFields { turn: 3, items: &[("k", "x")] };
        assert(!turn_metadata_at(row, other_key, 0));
        assert(!turn_metadata_at(row, other_value, 0));
        assert(forall |i: int| 0 <= i < row.items@.len() ==> #[trigger] turn_metadata_at(row, row, i));
        if let BindPayload::Metadata { expected: Some(wanted), observed } = payload {
            if equal {
                assert forall |i: int| 0 <= i < wanted.items@.len() implies
                    (#[trigger] wanted.items@[i]).0@ == observed@[0].items@[i].0@
                    && wanted.items@[i].1@ == observed@[0].items@[i].1@ by {
                    assert(turn_metadata_at(wanted, observed@[0], i));
                }
            }
        }
    }
    let ghost exact = (equal ==> match payload {
        BindPayload::Intent { expected, observed } => expected.kind@ == observed.kind@
            && ((expected.value is None && observed.value is None) || (expected.value matches Some(a) && observed.value matches Some(b) && a@ == b@)) && ((expected.decision is None && observed.decision is None) || (expected.decision matches Some(a) && observed.decision matches Some(b) && a@ == b@)),
        BindPayload::Text { expected, observed } => (expected is None && observed@.len() == 0)
            || (expected matches Some(value) && observed@.len() == 1 && observed@[0]@ == value@),
        BindPayload::Metadata { expected, observed } => (expected is None && observed@.len() == 0)
            || (expected matches Some(row) && observed@.len() == 1 && row.turn == observed@[0].turn
                && row.items@.len() == observed@[0].items@.len()
                && (forall |i: int| 0 <= i < row.items@.len() ==>
                    (#[trigger] row.items@[i]).0@ == observed@[0].items@[i].0@
                    && row.items@[i].1@ == observed@[0].items@[i].1@)),
    }) && !different && !repeated && !extra && original && !different_key && !different_value;
    assert(exact); // checks turn_payload_result with turn_client::check_turn_payload in fenced_timeout::turn::payload_requires_exact_intent_text_and_ordered_metadata
}

pub fn check_turn_evidence_key(expected: EvidenceKey<'_>, observed: Option<EvidenceKey<'_>>) {
    let equal = turn_evidence_key(expected, observed);
    proof {
        reveal_strlit("a");
        reveal_strlit("i");
        reveal_strlit("x");
        reveal_strlit("at");
        reveal_strlit("ax");
    }
    let claim = TurnClaim { agent: "a", command: "i", holder: "h", fence: 2 };
    let dispatch = DispatchStamp {
        sequence: 8, turn: 3, generation: 2, fenced_at: "at", delivery: LedgerDelivery::DispatchFenced,
    };
    let key = EvidenceKey { claim, dispatch: Some(dispatch) };
    let same = turn_evidence_key(key, Some(key));
    let missing = turn_evidence_key(key, Some(EvidenceKey { dispatch: None, ..key }));
    let newer = turn_evidence_key(key, Some(EvidenceKey { claim: TurnClaim { fence: 3, ..claim }, ..key }));
    let stale = turn_evidence_key(key, Some(EvidenceKey {
        dispatch: Some(DispatchStamp { generation: 1, ..dispatch }), ..key
    }));
    let agent = turn_evidence_key(key, Some(EvidenceKey { claim: TurnClaim { agent: "x", ..claim }, ..key }));
    let command = turn_evidence_key(key, Some(EvidenceKey { claim: TurnClaim { command: "x", ..claim }, ..key }));
    let sequence = turn_evidence_key(key, Some(EvidenceKey {
        dispatch: Some(DispatchStamp { sequence: 9, ..dispatch }), ..key
    }));
    let delivery = turn_evidence_key(key, Some(EvidenceKey {
        dispatch: Some(DispatchStamp { delivery: LedgerDelivery::WriteConfirmed, ..dispatch }), ..key
    }));
    let timestamp = turn_evidence_key(key, Some(EvidenceKey {
        dispatch: Some(DispatchStamp { fenced_at: "ax", ..dispatch }), ..key
    }));
    let ghost exact = (equal ==> (observed matches Some(current)
        && current.claim.agent@ == expected.claim.agent@ && current.claim.command@ == expected.claim.command@
        && current.claim.fence == expected.claim.fence && current.claim.holder@ == expected.claim.holder@
        && (expected.dispatch is None ==> current.dispatch is None)
        && (expected.dispatch matches Some(original) ==> (current.dispatch matches Some(actual)
            && actual.generation == original.generation && actual.turn == original.turn
            && actual.sequence == original.sequence && actual.delivery == original.delivery
            && actual.fenced_at@ == original.fenced_at@))))
        && same && !missing && !newer && !stale && !agent && !command && !sequence && !delivery && !timestamp;
    assert(exact); // checks turn_evidence_key_result with turn_client::check_turn_evidence_key in fenced_timeout::turn::dispatch_evidence_requires_the_original_lease_and_publication
}

pub fn check_turn_log_observation(event: LogObservation<'_>) {
    let step = turn_log_observation(event);
    let advance = turn_log_observation(LogObservation::Entry {
        sealed: false, agent: "a", expected: "a", cursor: 9, sequence: 10, valid_clock: true,
    });
    proof {
        reveal_strlit("origin");
        reveal_strlit("other");
    }
    let start = turn_log_observation(LogObservation::Start {
        sequence: 3, turn: 3, expected: 7, message: true, origin: None, expected_origin: "origin",
    });
    let selected = turn_log_observation(LogObservation::Start {
        sequence: 7, turn: 7, expected: 7, message: true, origin: Some("origin"), expected_origin: "origin",
    });
    let foreign = turn_log_observation(LogObservation::Start {
        sequence: 7, turn: 7, expected: 7, message: true, origin: Some("other"), expected_origin: "origin",
    });
    let fence = turn_log_observation(LogObservation::Fence {
        sequence: 8, expected: 8, at: "at", fenced_at: "at", exact_log: true,
        message: false, active: Some(7), turn: 7,
    });
    let unfenced = turn_log_observation(LogObservation::Fence {
        sequence: 8, expected: 8, at: "at", fenced_at: "at", exact_log: true,
        message: false, active: None, turn: 7,
    });
    let applied = turn_log_observation(LogObservation::Delivery {
        sequence: 8, expected: 8, kind: "interrupt", expected_kind: "interrupt",
        state: LedgerDelivery::WriteConfirmed,
    });
    let failed = turn_log_observation(LogObservation::Delivery {
        sequence: 8, expected: 8, kind: "interrupt", expected_kind: "interrupt",
        state: LedgerDelivery::PreWriteFailed,
    });
    let completed = turn_log_observation(LogObservation::End {
        turn: 3, expected: 3, active: Some(3), message: true, interrupt: false,
        interrupted: false, failed: false, delivery: LedgerDelivery::WriteConfirmed,
    });
    let cancelled = turn_log_observation(LogObservation::End {
        turn: 3, expected: 3, active: Some(3), message: true, interrupt: false,
        interrupted: true, failed: false, delivery: LedgerDelivery::WriteConfirmed,
    });
    let rejected = turn_log_observation(LogObservation::End {
        turn: 3, expected: 3, active: Some(3), message: true, interrupt: false,
        interrupted: false, failed: true, delivery: LedgerDelivery::PreWriteFailed,
    });
    let approval = turn_log_observation(LogObservation::Approval {
        message: true, terminal: false, active: Some(3), turn: 3,
    });
    let closed = turn_log_observation(LogObservation::Approval {
        message: true, terminal: true, active: Some(3), turn: 3,
    });
    let deferred = turn_log_observation(LogObservation::Deferred {
        source: true, prewrite: true, prior: Some((8, "at")), sequence: 9, at: "at",
        expected: Some("detail"), detail: "detail",
    });
    let skipped = turn_log_observation(LogObservation::Entry {
        sealed: false, agent: "a", expected: "a", cursor: 9, sequence: 11, valid_clock: true,
    });
    let missed = turn_log_observation(LogObservation::End {
        turn: 3, expected: 3, active: Some(3), message: false, interrupt: true,
        interrupted: false, failed: false, delivery: LedgerDelivery::RecoveryRequired,
    });
    let late = turn_log_observation(LogObservation::Delivery {
        sequence: 8, expected: 8, kind: "interrupt", expected_kind: "interrupt",
        state: LedgerDelivery::RecoveryRequired,
    });
    let gap = turn_log_observation(LogObservation::Deferred {
        source: true, prewrite: true, prior: Some((8, "at")), sequence: 10, at: "at",
        expected: Some("detail"), detail: "detail",
    });
    let ghost exact = (step is Advance ==> (event matches LogObservation::Entry {
        sealed, agent, expected, cursor, sequence, valid_clock,
    } && !sealed && agent@ == expected@ && valid_clock && sequence as int == cursor as int + 1))
        && (step is Fence ==> (event matches LogObservation::Fence {
            sequence, expected, at, fenced_at, exact_log, message, active, turn,
        } && sequence == expected && exact_log && at@ == fenced_at@ && (message || active == Some(turn))))
        && (step is Deferred ==> (event matches LogObservation::Deferred {
            source, prewrite, prior, sequence, at, expected, detail,
        } && source && prewrite && (prior matches Some((last, stamp))
            && last as int + 1 == sequence as int && stamp@ == at@)
            && (expected matches Some(value) && value@ == detail@)))
        && advance is Advance && skipped is Corrupt && missed is Missed && late is KeepAmbiguity && gap is Ignore
        && start is Start && selected is StartExpected && foreign is BadOrigin
        && fence is Fence && unfenced is Corrupt && applied is ApplyDelivery && failed is PreWrite
        && completed is Complete && cancelled is Cancel && rejected is Fail
        && approval is Approval && closed is Ignore && deferred is Deferred;
    assert(exact); // checks turn_log_observation_result with turn_client::check_turn_log_observation in fenced_timeout::turn::log_observation_requires_order_and_preserves_ambiguous_interrupts
}

pub fn check_turn_resolution(observed: ResolutionObservation<u64>) {
    let step = turn_resolution(observed);
    let last = turn_resolution(ResolutionObservation::<u64>::Approval { remaining: 0 });
    let other = turn_resolution(ResolutionObservation::<u64>::Approval { remaining: 1 });
    let original = turn_resolution(ResolutionObservation::Failure { retained: Some(7u64), fallback: 9u64 });
    let fallback = turn_resolution(ResolutionObservation::Failure { retained: None, fallback: 9u64 });
    let ghost exact = (step is Resume ==> (observed matches ResolutionObservation::Approval { remaining }
        && remaining == 0)) && last is Resume && other is Keep
        && (original matches ResolutionStep::Record(code) && code == 7)
        && (fallback matches ResolutionStep::Record(code) && code == 9);
    assert(exact); // checks turn_resolution_result with turn_client::check_turn_resolution in fenced_timeout::turn::resolution_retains_the_first_failure_and_waits_for_all_approvals
}

pub fn check_turn_attachment(waiting: bool, append: bool, delay: Option<u128>, floor: u128) {
    let step = turn_attachment(waiting, append, delay, floor);
    let immediate = turn_attachment(false, true, None, 5);
    let control = turn_attachment(true, false, None, 5);
    let read = turn_attachment(true, true, None, 5);
    let minimum = turn_attachment(true, true, Some(3), 5);
    let longer = turn_attachment(true, true, Some(7), 5);
    let ghost exact = (step matches AttachmentStep::Append(nanos) ==> waiting && append
        && (delay matches Some(initial) && nanos >= initial && nanos >= floor))
        && immediate is Immediate && control is Control && read is ReadDelay
        && (minimum matches AttachmentStep::Append(n) && n == 5)
        && (longer matches AttachmentStep::Append(n) && n == 7);
    assert(exact); // checks turn_attachment_result with turn_client::check_turn_attachment in fenced_timeout::turn::attachment_wait_preserves_the_append_fallback_only
}

pub fn check_turn_held(record: HeldCommand<'_>, claim: TurnClaim<'_>, now: Option<u64>) {
    let allowed = turn_held(record, claim, now);
    let wanted = TurnClaim { agent: "a", command: "i", holder: "h", fence: 2 };
    let held = HeldCommand { agent: "a", command: "i", terminal: false, lease: Some((wanted, Some(5))) };
    let timely = turn_held(held, wanted, Some(4));
    let expired = turn_held(held, wanted, Some(5));
    let stale = turn_held(held, TurnClaim { fence: 3, ..wanted }, Some(4));
    let missing = turn_held(held, wanted, None);
    let terminal = turn_held(HeldCommand { terminal: true, ..held }, wanted, Some(4));
    let ghost exact = (allowed ==> record.agent@ == claim.agent@ && record.command@ == claim.command@
        && !record.terminal && (record.lease matches Some((lease, Some(end))) && now matches Some(at)
            && lease.agent@ == claim.agent@ && lease.command@ == claim.command@
            && lease.holder@ == claim.holder@ && lease.fence == claim.fence && at < end))
        && timely && !expired && !stale && !missing && !terminal;
    assert(exact); // checks turn_held_result with turn_client::check_turn_held in fenced_timeout::turn::only_the_live_claim_can_change_the_nonterminal_row
}

pub fn check_turn_pacing(input: PacingInput) {
    let step = turn_pacing(input);
    let first = turn_pacing(PacingInput::Append {
        interactive_source: true, ordinary_actor: true, message: true,
        now: Some(29), deadline: Some(121), admitted: Some(0),
    });
    let later = turn_pacing(PacingInput::Append {
        interactive_source: true, ordinary_actor: true, message: true,
        now: Some(30), deadline: Some(121), admitted: Some(0),
    });
    let old = turn_pacing(PacingInput::Append {
        interactive_source: true, ordinary_actor: true, message: true,
        now: Some(120), deadline: Some(121), admitted: Some(0),
    });
    let requested = turn_pacing(PacingInput::Cooldown {
        interrupt: true, requested: 4, remaining: 5, control: 1,
    });
    let due = turn_pacing(PacingInput::Append {
        interactive_source: true, ordinary_actor: true, message: true,
        now: Some(30), deadline: Some(30), admitted: Some(0),
    });
    let missing = turn_pacing(PacingInput::Append {
        interactive_source: true, ordinary_actor: true, message: true,
        now: None, deadline: Some(120), admitted: Some(0),
    });
    let bad_deadline = turn_pacing(PacingInput::Append {
        interactive_source: true, ordinary_actor: true, message: true,
        now: Some(30), deadline: None, admitted: Some(0),
    });
    let future = turn_pacing(PacingInput::Append {
        interactive_source: true, ordinary_actor: true, message: true,
        now: Some(30), deadline: Some(120), admitted: Some(31),
    });
    let tie = turn_pacing(PacingInput::Cooldown { interrupt: true, requested: 5, remaining: 5, control: 1 });
    let short = turn_pacing(PacingInput::Cooldown { interrupt: true, requested: 5, remaining: 0, control: 1 });
    let normal = turn_pacing(PacingInput::Cooldown { interrupt: false, requested: 5, remaining: 5, control: 1 });
    let ghost exact = (step is Control ==> (input matches PacingInput::Cooldown {
        interrupt, requested, remaining, control,
    } && interrupt && requested >= remaining && control < remaining))
        && first is OneSecond && later is FiveSeconds && old is Normal
        && tie is Control && short is Remaining && normal is Remaining
        && requested is Requested && due is Normal && missing is Normal && bad_deadline is Normal && future is Normal;
    assert(exact); // checks turn_pacing_result with turn_client::check_turn_pacing in fenced_timeout::turn::cooldown_preserves_retry_and_queue_deadline_ties
}

pub fn check_turn_authority(check: AuthorityCheck<'_>) {
    let step = turn_authority(check);
    proof {
        reveal_strlit("s");
        reveal_strlit("x");
        reveal_strlit("at");
        reveal_strlit("ax");
    }
    let ordinary_window = turn_authority(AuthorityCheck::Window { remaining: 1, credit: false });
    let read = turn_authority(AuthorityCheck::Source { continuation: false, guard: false });
    let valid_scope = turn_authority(AuthorityCheck::Scope { exact: true });
    let invalid_scope = turn_authority(AuthorityCheck::Scope { exact: false });
    let invalid_parent = turn_authority(AuthorityCheck::Lineage { exact: false, credit: true });
    let expired = turn_authority(AuthorityCheck::Window { remaining: 0, credit: true });
    let source = turn_authority(AuthorityCheck::Source { continuation: true, guard: false });
    let guard = turn_authority(AuthorityCheck::Source { continuation: false, guard: true });
    let revoked = turn_authority(AuthorityCheck::Revoked);
    let unavailable = turn_authority(AuthorityCheck::Unavailable);
    let renewal = turn_authority(AuthorityCheck::RenewalRequired);
    let timeout = turn_authority(AuthorityCheck::GuardTimeout);
    let snapshot = turn_authority(AuthorityCheck::SnapshotTimeout);
    let policy = PolicyStamp { sandbox: "s", created_at: "at", revision: 7 };
    let original = turn_authority(AuthorityCheck::Policy { original: policy, current: policy });
    let sandbox = turn_authority(AuthorityCheck::Policy {
        original: policy, current: PolicyStamp { sandbox: "x", ..policy },
    });
    let created = turn_authority(AuthorityCheck::Policy {
        original: policy, current: PolicyStamp { created_at: "ax", ..policy },
    });
    let changed = turn_authority(AuthorityCheck::Policy {
        original: policy, current: PolicyStamp { revision: 8, ..policy },
    });
    let ordinary = turn_authority(AuthorityCheck::Lineage { exact: true, credit: false });
    let credit = turn_authority(AuthorityCheck::Lineage { exact: true, credit: true });
    let ghost exact = (step is ReadScope ==> (check matches AuthorityCheck::Policy { original, current }
        && original.sandbox@ == current.sandbox@ && original.created_at@ == current.created_at@
        && original.revision == current.revision))
        && expired is Revalidate && source is NotFound && guard is CheckSource
        && revoked is NotFound && unavailable is Unavailable && renewal is Unavailable
        && timeout is Unavailable && snapshot is Revalidate
        && changed is Conflict && ordinary is Accept && credit is Credit
        && ordinary_window is Resource && read is ReadSnapshot && original is ReadScope
        && valid_scope is CheckLineage && invalid_scope is Conflict && invalid_parent is Conflict
        && sandbox is Conflict && created is Conflict;
    assert(exact); // checks turn_authority_result with turn_client::check_turn_authority in fenced_timeout::turn::authority_checks_the_original_policy_and_source_before_input
}

pub fn check_turn_scope(original: TurnScope<'_>, observed: TurnScope<'_>) {
    let equal = turn_scope(original, observed);
    proof {
        reveal_strlit("s");
        reveal_strlit("a");
        reveal_strlit("x");
        reveal_strlit("y");
    }
    let scope = TurnScope { sandbox: "s", agent: Some("a"), owner: TurnOwner::Person("x"), isolated: true };
    let same = turn_scope(scope, scope);
    let organization = TurnScope { owner: TurnOwner::Organization("x"), ..scope };
    let same_organization = turn_scope(organization, organization);
    let other_org = turn_scope(organization, TurnScope { owner: TurnOwner::Organization("y"), ..scope });
    let other_agent = turn_scope(scope, TurnScope { agent: Some("x"), ..scope });
    let changed_subject = turn_scope(scope, TurnScope { owner: TurnOwner::Person("y"), ..scope });
    let changed_sandbox = turn_scope(scope, TurnScope { sandbox: "x", ..scope });
    let changed_agent = turn_scope(scope, TurnScope { agent: None, ..scope });
    let changed = turn_scope(scope, TurnScope { owner: TurnOwner::Organization("x"), ..scope });
    let isolated = turn_scope(scope, TurnScope { isolated: false, ..scope });
    let ghost exact = (equal ==> ((original.agent is None && observed.agent is None) || (original.agent matches Some(a) && observed.agent matches Some(b) && a@ == b@)) && original.sandbox@ == observed.sandbox@
        && original.isolated == observed.isolated) && same && !changed && !isolated
        && same_organization && !other_org && !other_agent && !changed_subject && !changed_sandbox && !changed_agent;
    assert(exact); // checks turn_scope_result with turn_client::check_turn_scope in fenced_timeout::turn::scope_rejects_a_changed_owner_or_isolation
}

pub fn check_turn_lineage(original: Option<TurnLineage<'_>>, observed: Option<TurnLineage<'_>>, profile: bool) {
    let equal = turn_lineage(original, observed, profile);
    proof {
        reveal_strlit("x");
        reveal_strlit("a");
        reveal_strlit("t");
        reveal_strlit("o");
        reveal_strlit("s");
        reveal_strlit("w");
        reveal_strlit("r");
        reveal_strlit("p");
        reveal_strlit("b");
        reveal_strlit("c");
    }
    let row = TurnLineage {
        agent: "a", created: "t", owner: "o", sandbox: "s", workspace: "w", worktree: "r",
        agent_revision: 1, workspace_id: "w", workspace_created: "t", workspace_revision: 2,
        worktree_id: "r", path: "p", branch: "b", base: "c", assigned: Some("a"), worktree_revision: 3,
    };
    let same = turn_lineage(Some(row), Some(row), true);
    let missing = turn_lineage(Some(row), None, true);
    let absent = turn_lineage(None, Some(row), true);
    let rollback = turn_lineage(Some(row), Some(TurnLineage { worktree_revision: 2, ..row }), true);
    let changed = turn_lineage(Some(row), Some(row), false);
    let advanced = turn_lineage(Some(row), Some(TurnLineage {
        agent_revision: 2, workspace_revision: 3, worktree_revision: 4, ..row
    }), true);
    let agent_rollback = turn_lineage(Some(row), Some(TurnLineage { agent_revision: 0, ..row }), true);
    let workspace_rollback = turn_lineage(Some(row), Some(TurnLineage { workspace_revision: 1, ..row }), true);
    let agent = turn_lineage(Some(row), Some(TurnLineage { agent: "x", ..row }), true);
    let created = turn_lineage(Some(row), Some(TurnLineage { created: "x", ..row }), true);
    let owner = turn_lineage(Some(row), Some(TurnLineage { owner: "x", ..row }), true);
    let sandbox = turn_lineage(Some(row), Some(TurnLineage { sandbox: "x", ..row }), true);
    let workspace = turn_lineage(Some(row), Some(TurnLineage { workspace: "x", ..row }), true);
    let worktree = turn_lineage(Some(row), Some(TurnLineage { worktree: "x", ..row }), true);
    let parent = turn_lineage(Some(row), Some(TurnLineage { workspace_id: "x", ..row }), true);
    let parent_birth = turn_lineage(Some(row), Some(TurnLineage { workspace_created: "x", ..row }), true);
    let tree = turn_lineage(Some(row), Some(TurnLineage { worktree_id: "x", ..row }), true);
    let path = turn_lineage(Some(row), Some(TurnLineage { path: "x", ..row }), true);
    let branch = turn_lineage(Some(row), Some(TurnLineage { branch: "x", ..row }), true);
    let base = turn_lineage(Some(row), Some(TurnLineage { base: "x", ..row }), true);
    let reassigned = turn_lineage(Some(row), Some(TurnLineage { assigned: Some("x"), ..row }), true);
    let assignment = turn_lineage(Some(row), Some(TurnLineage { assigned: None, ..row }), true);
    let ghost exact = (equal ==> (original matches Some(left) && observed matches Some(right)
        && profile && left.agent@ == right.agent@ && left.created@ == right.created@
        && left.agent_revision <= right.agent_revision && left.workspace_revision <= right.workspace_revision
        && left.worktree_revision <= right.worktree_revision && ((left.assigned is None && right.assigned is None) || (left.assigned matches Some(a) && right.assigned matches Some(b) && a@ == b@))))
        && same && !missing && !absent && !rollback && !changed && advanced && !agent_rollback && !workspace_rollback
        && !agent && !created && !owner && !sandbox && !workspace && !worktree
        && !parent && !parent_birth && !tree && !path && !branch && !base && !assignment && !reassigned;
    assert(exact); // checks turn_lineage_result with turn_client::check_turn_lineage in fenced_timeout::turn::lineage_preserves_parent_identity_and_allows_revision_advances
}

pub fn check_turn_preparation(check: PreparationCheck<u64>) {
    let step = turn_preparation(check);
    let live = turn_preparation::<u64>(PreparationCheck::Row {
        queued: true, dispatched: false, lease_until: Some(11), now: Some(10), deadline: Some(20),
    });
    let available = turn_preparation::<u64>(PreparationCheck::Row {
        queued: true, dispatched: false, lease_until: Some(10), now: Some(10), deadline: Some(20),
    });
    let expired = turn_preparation::<u64>(PreparationCheck::Row {
        queued: true, dispatched: false, lease_until: None, now: Some(20), deadline: Some(20),
    });
    let stopped = turn_preparation::<u64>(PreparationCheck::Row {
        queued: false, dispatched: false, lease_until: None, now: Some(10), deadline: Some(20),
    });
    let dispatched = turn_preparation::<u64>(PreparationCheck::Row {
        queued: true, dispatched: true, lease_until: None, now: Some(10), deadline: Some(20),
    });
    let unclaimed = turn_preparation::<u64>(PreparationCheck::Row {
        queued: true, dispatched: false, lease_until: None, now: Some(10), deadline: Some(20),
    });
    let missing_clock = turn_preparation::<u64>(PreparationCheck::Row {
        queued: true, dispatched: false, lease_until: Some(11), now: None, deadline: Some(20),
    });
    let missing_deadline = turn_preparation::<u64>(PreparationCheck::Row {
        queued: true, dispatched: false, lease_until: None, now: Some(10), deadline: None,
    });
    let plain = turn_preparation::<u64>(PreparationCheck::Authority { supplied: false, exact_revival: false });
    let revival = turn_preparation::<u64>(PreparationCheck::Authority { supplied: true, exact_revival: true });
    let other = turn_preparation::<u64>(PreparationCheck::Authority { supplied: true, exact_revival: false });
    let retry = turn_preparation::<u64>(PreparationCheck::Outcome { rejection: None });
    let refusal = turn_preparation(PreparationCheck::Outcome { rejection: Some(17u64) });
    let channel = turn_preparation::<u64>(PreparationCheck::Delay {
        channel_actor: true, channel_source: true, priority: 1,
    });
    let urgent = turn_preparation::<u64>(PreparationCheck::Delay {
        channel_actor: false, channel_source: false, priority: 0,
    });
    let ordinary = turn_preparation::<u64>(PreparationCheck::Delay {
        channel_actor: true, channel_source: false, priority: 1,
    });
    let source_only = turn_preparation::<u64>(PreparationCheck::Delay {
        channel_actor: false, channel_source: true, priority: 1,
    });
    let ghost exact = (step matches PreparationStep::Reject(code) ==>
        (check matches PreparationCheck::Outcome { rejection } && rejection == Some(code)))
        && live is Stop && available is CheckAuthority && expired is Stop
        && stopped is Stop && dispatched is Stop && unclaimed is CheckAuthority
        && missing_clock is CheckAuthority && missing_deadline is CheckAuthority
        && plain is PrepareQueued && revival is PrepareRevival && other is Corrupt
        && retry is Recheck && refusal == PreparationStep::Reject(17)
        && channel is Fast && urgent is Fast && ordinary is ReadAge && source_only is ReadAge;
    assert(exact); // checks turn_preparation_result with turn_client::check_turn_preparation in fenced_timeout::turn::preparation_stops_at_the_deadline_and_preserves_rejections
}

pub fn check_turn_claim_access(check: ClaimAccess<'_>) {
    let step = turn_claim_access(check);
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
    }
    let personal = turn_claim_access(ClaimAccess::Personal {
        caller: "a", owner: TurnOwner::Person("a"), direct_subject: Some("a"), continuation: false,
    });
    let other = turn_claim_access(ClaimAccess::Personal {
        caller: "a", owner: TurnOwner::Person("a"), direct_subject: Some("b"), continuation: false,
    });
    let foreign = turn_claim_access(ClaimAccess::Personal {
        caller: "a", owner: TurnOwner::Person("b"), direct_subject: Some("a"), continuation: false,
    });
    let indirect = turn_claim_access(ClaimAccess::Personal {
        caller: "a", owner: TurnOwner::Person("a"), direct_subject: None, continuation: false,
    });
    let continuation = turn_claim_access(ClaimAccess::Personal {
        caller: "a", owner: TurnOwner::Person("a"), direct_subject: Some("a"), continuation: true,
    });
    let org = turn_claim_access(ClaimAccess::Personal {
        caller: "a", owner: TurnOwner::Organization("a"), direct_subject: Some("a"), continuation: false,
    });
    let authorized = turn_claim_access(ClaimAccess::Source { allowed: true });
    let unguarded = turn_claim_access(ClaimAccess::Source { allowed: false });
    let corrupt = turn_claim_access(ClaimAccess::Ledger { valid: false });
    let checked = turn_claim_access(ClaimAccess::Ledger { valid: true });
    let denied = turn_claim_access(ClaimAccess::Envelope { allowed: false });
    let allowed = turn_claim_access(ClaimAccess::Envelope { allowed: true });
    let missing = turn_claim_access(ClaimAccess::Lease { present: false });
    let present = turn_claim_access(ClaimAccess::Lease { present: true });
    let retained = turn_claim_access(ClaimAccess::Held { valid: true, dispatched: true });
    let stale = turn_claim_access(ClaimAccess::Held { valid: false, dispatched: false });
    let live = turn_claim_access(ClaimAccess::Held { valid: true, dispatched: false });
    let effective = turn_claim_access(ClaimAccess::Effective { valid: true });
    let changed = turn_claim_access(ClaimAccess::Effective { valid: false });
    let ghost exact = (step is Fund ==> (check matches ClaimAccess::Held { valid, dispatched }
        && valid && !dispatched)) && personal is ReadLease && other is Forbidden && org is Forbidden
        && foreign is Forbidden && indirect is Forbidden && continuation is Forbidden
        && authorized is ValidateLedger && unguarded is Forbidden && corrupt is Corrupt && checked is CheckAuthority
        && denied is Forbidden && allowed is ReadLease && missing is Conflict && present is CheckLease
        && retained is Conflict && stale is Conflict && live is Fund && effective is Execute && changed is Conflict;
    assert(exact); // checks turn_claim_access_result with turn_client::check_turn_claim_access in fenced_timeout::turn::claim_access_excludes_foreign_actors_and_previously_dispatched_work
}

pub fn check_turn_interrupt_gate(check: InterruptCheck) {
    let step = turn_interrupt_gate(check);
    let refused = turn_interrupt_gate(InterruptCheck::Status { mode: InterruptMode::Other, turn: None });
    let wrong_status = turn_interrupt_gate(InterruptCheck::Status { mode: InterruptMode::Other, turn: Some(4) });
    let zero = turn_interrupt_gate(InterruptCheck::Status { mode: InterruptMode::Working, turn: Some(0) });
    let absent = turn_interrupt_gate(InterruptCheck::Status { mode: InterruptMode::WaitingApproval, turn: None });
    let active = turn_interrupt_gate(InterruptCheck::Status { mode: InterruptMode::Working, turn: Some(1) });
    let approval = turn_interrupt_gate(InterruptCheck::Status { mode: InterruptMode::WaitingApproval, turn: Some(3) });
    let first = turn_interrupt_gate(InterruptCheck::First { delivery: Some(FirstSend::Queued) });
    let fenced = turn_interrupt_gate(InterruptCheck::First { delivery: Some(FirstSend::DispatchFenced) });
    let pending = turn_interrupt_gate(InterruptCheck::First { delivery: Some(FirstSend::RecoveryRequired) });
    let confirmed = turn_interrupt_gate(InterruptCheck::First { delivery: Some(FirstSend::WriteConfirmed) });
    let no_first = turn_interrupt_gate(InterruptCheck::First { delivery: None });
    let observed = turn_interrupt_gate(InterruptCheck::First { delivery: Some(FirstSend::ExecutionObserved) });
    let complete = turn_interrupt_gate(InterruptCheck::First { delivery: Some(FirstSend::Completed) });
    let failed = turn_interrupt_gate(InterruptCheck::First { delivery: Some(FirstSend::Failed) });
    let busy = turn_interrupt_gate(InterruptCheck::Operation {
        installing: true, dispatch: Some((LedgerDelivery::DispatchFenced, 4)),
    });
    let blocked = turn_interrupt_gate(InterruptCheck::Operation {
        installing: true, dispatch: Some((LedgerDelivery::RecoveryRequired, 7)),
    });
    let running = turn_interrupt_gate(InterruptCheck::Operation {
        installing: false, dispatch: Some((LedgerDelivery::DispatchFenced, 4)),
    });
    let recovery = turn_interrupt_gate(InterruptCheck::Operation {
        installing: false, dispatch: Some((LedgerDelivery::RecoveryRequired, 7)),
    });
    let clear = turn_interrupt_gate(InterruptCheck::Operation { installing: false, dispatch: None });
    let written = turn_interrupt_gate(InterruptCheck::Operation {
        installing: false, dispatch: Some((LedgerDelivery::WriteConfirmed, 8)),
    });
    let received = turn_interrupt_gate(InterruptCheck::Operation {
        installing: false, dispatch: Some((LedgerDelivery::ExecutionObserved, 8)),
    });
    let rejected = turn_interrupt_gate(InterruptCheck::Operation {
        installing: false, dispatch: Some((LedgerDelivery::PreWriteFailed, 8)),
    });
    let lost = turn_interrupt_gate(InterruptCheck::Operation {
        installing: false, dispatch: Some((LedgerDelivery::RuntimeLost, 8)),
    });
    let ghost exact = (step is RequestProof ==> (check matches InterruptCheck::Status { mode, turn }
        && !(mode is Other) && (turn matches Some(seq) && seq > 0)))
        && refused is StatusConflict && wrong_status is StatusConflict && zero is NoActiveTurn && absent is NoActiveTurn
        && active is RequestProof && approval is RequestProof && first is FirstReserved
        && fenced is FirstReserved && pending is FirstReserved && confirmed is CheckOperation
        && no_first is CheckOperation && observed is CheckOperation && complete is CheckOperation && failed is CheckOperation
        && busy is StatusConflict && blocked is StatusConflict && running == InterruptStep::InProgress(4)
        && recovery == InterruptStep::RecoveryRequired(7) && clear is CheckParent
        && written is CheckParent && received is CheckParent && rejected is CheckParent && lost is CheckParent;
    assert(exact); // checks turn_interrupt_gate_result with turn_client::check_turn_interrupt_gate in fenced_timeout::turn::interrupt_preserves_status_first_send_and_dispatch_refusal_order
}

pub fn check_turn_memory_bind(check: MemoryBind) {
    let step = turn_memory_bind(check);
    let no_claim = turn_memory_bind(MemoryBind::Start { claim: false });
    let claim = turn_memory_bind(MemoryBind::Start { claim: true });
    let absent_custody = turn_memory_bind(MemoryBind::Custody { lane: false, agent: false });
    let missing_lane = turn_memory_bind(MemoryBind::Custody { lane: false, agent: true });
    let missing_agent = turn_memory_bind(MemoryBind::Custody { lane: true, agent: false });
    let observed = turn_memory_bind(MemoryBind::Custody { lane: true, agent: true });
    let fenced = turn_memory_bind(MemoryBind::Policy { execution: true, policy: true });
    let resource = turn_memory_bind(MemoryBind::Policy { execution: true, policy: false });
    let policy = turn_memory_bind(MemoryBind::Policy { execution: false, policy: true });
    let ordinary = turn_memory_bind(MemoryBind::Policy { execution: false, policy: false });
    let missing = turn_memory_bind(MemoryBind::Personal { sandbox: false, personal: None });
    let broken = turn_memory_bind(MemoryBind::Personal { sandbox: true, personal: None });
    let foreign = turn_memory_bind(MemoryBind::Personal { sandbox: true, personal: Some(false) });
    let owner = turn_memory_bind(MemoryBind::Personal { sandbox: true, personal: Some(true) });
    let absent = turn_memory_bind(MemoryBind::Parent { continuation: false, retained: false });
    let parent = turn_memory_bind(MemoryBind::Parent { continuation: true, retained: true });
    let orphan = turn_memory_bind(MemoryBind::Parent { continuation: true, retained: false });
    let audit = turn_memory_bind(MemoryBind::Bound { execution: true });
    let done = turn_memory_bind(MemoryBind::Bound { execution: false });
    let ghost exact = (step is Audit ==> (check matches MemoryBind::Bound { execution } && execution))
        && no_claim is Done && claim is ReadCustody && absent_custody is Conflict && missing_lane is Conflict && missing_agent is Conflict
        && observed is ReadPolicy && fenced is ValidateExecution && resource is ValidateExecution && policy is ReadPersonal && ordinary is ReadCommand
        && missing is Conflict && broken is Corrupt && foreign is Conflict && owner is ReadCommand
        && absent is Bind && parent is ValidateParent && orphan is Conflict && audit is Audit && done is Done;
    assert(exact); // checks turn_memory_bind_result with turn_client::check_turn_memory_bind in fenced_timeout::turn::memory_dispatch_checks_policy_and_parent_before_audit
}

pub fn check_turn_reconcile_hint(observed: Option<ReconcileHint<'_>>) {
    let step = turn_reconcile_hint(observed);
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
    }
    let row = ReconcileHint {
        agent: "a", dispatch_agent: "a", live: true, working: true, generation: Some(5),
        dispatched_generation: 5, active_turn: Some(3), dispatched_turn: 3, cursor: 8, head: 8,
        delivery: LedgerDelivery::ExecutionObserved, terminal: false, in_progress: true,
        failure: false, leased: false, message: true, ordinary_append: true,
    };
    let current = turn_reconcile_hint(Some(row));
    let missing = turn_reconcile_hint(None);
    let later = turn_reconcile_hint(Some(ReconcileHint { head: 9, ..row }));
    let behind = turn_reconcile_hint(Some(ReconcileHint { head: 7, ..row }));
    let foreign = turn_reconcile_hint(Some(ReconcileHint { agent: "b", ..row }));
    let generation = turn_reconcile_hint(Some(ReconcileHint { generation: Some(6), ..row }));
    let turn = turn_reconcile_hint(Some(ReconcileHint { active_turn: None, ..row }));
    let control = turn_reconcile_hint(Some(ReconcileHint { message: false, active_turn: None, ..row }));
    let leased = turn_reconcile_hint(Some(ReconcileHint { leased: true, ..row }));
    let pending = turn_reconcile_hint(Some(ReconcileHint {
        leased: true, delivery: LedgerDelivery::RecoveryRequired, ..row
    }));
    let failure = turn_reconcile_hint(Some(ReconcileHint { failure: true, ..row }));
    let terminal = turn_reconcile_hint(Some(ReconcileHint { terminal: true, ..row }));
    let waiting = turn_reconcile_hint(Some(ReconcileHint { head: 9, working: false, ..row }));
    let stopped = turn_reconcile_hint(Some(ReconcileHint { live: false, ..row }));
    let nonordinary = turn_reconcile_hint(Some(ReconcileHint { head: 9, ordinary_append: false, ..row }));
    let idle = turn_reconcile_hint(Some(ReconcileHint { head: 9, in_progress: false, ..row }));
    let lost_turn = turn_reconcile_hint(Some(ReconcileHint { head: 9, active_turn: Some(4), ..row }));
    let still_held = turn_reconcile_hint(Some(ReconcileHint { head: 9, leased: true, ..row }));
    let no_generation = turn_reconcile_hint(Some(ReconcileHint { head: 9, generation: None, ..row }));
    let another = turn_reconcile_hint(Some(ReconcileHint { head: 9, agent: "b", ..row }));
    let failed = turn_reconcile_hint(Some(ReconcileHint { head: 9, failure: true, ..row }));
    let written = turn_reconcile_hint(Some(ReconcileHint {
        head: 9, delivery: LedgerDelivery::WriteConfirmed, ..row
    }));
    let uncertain = turn_reconcile_hint(Some(ReconcileHint {
        head: 9, delivery: LedgerDelivery::RecoveryRequired, ..row
    }));
    let held_written = turn_reconcile_hint(Some(ReconcileHint {
        leased: true, delivery: LedgerDelivery::WriteConfirmed, ..row
    }));
    let held_fenced = turn_reconcile_hint(Some(ReconcileHint {
        leased: true, delivery: LedgerDelivery::DispatchFenced, ..row
    }));
    let held_failed = turn_reconcile_hint(Some(ReconcileHint {
        leased: true, delivery: LedgerDelivery::PreWriteFailed, ..row
    }));
    let held_lost = turn_reconcile_hint(Some(ReconcileHint {
        leased: true, delivery: LedgerDelivery::RuntimeLost, ..row
    }));
    let ghost exact = (step is Current ==> (observed matches Some(item) && item.cursor == item.head
        && !item.failure && !item.terminal))
        && (step is Streaming ==> (observed matches Some(item) && item.cursor < item.head
            && item.ordinary_append && item.in_progress && !item.leased && item.working))
        && current is Current && later is Streaming && control is Current && pending is Current
        && missing is Read && behind is Read && foreign is Read && generation is Read && turn is Read
        && leased is Read && failure is Read && terminal is Read && waiting is Read
        && stopped is Read && nonordinary is Read && idle is Read && lost_turn is Read && still_held is Read
        && no_generation is Read && another is Read && failed is Read && written is Read && uncertain is Read
        && held_written is Read && held_fenced is Current && held_failed is Current && held_lost is Current;
    assert(exact); // checks turn_reconcile_hint_result with turn_client::check_turn_reconcile_hint in fenced_timeout::turn::reconciliation_hints_keep_the_exact_dispatch_and_streaming_prefix
}

pub fn check_turn_ownership(check: OwnershipCheck) {
    let step = turn_ownership(check);
    let ledger = turn_ownership(OwnershipCheck::Scope { configured: false, needs_agent: true });
    let personal = turn_ownership(OwnershipCheck::Scope { configured: true, needs_agent: false });
    let owner = turn_ownership(OwnershipCheck::Scope { configured: true, needs_agent: true });
    let prompt = turn_ownership(OwnershipCheck::Prompt { owned: true, message: true, can_start: None });
    let busy = turn_ownership(OwnershipCheck::Prompt { owned: true, message: true, can_start: Some(false) });
    let ready = turn_ownership(OwnershipCheck::Prompt { owned: true, message: true, can_start: Some(true) });
    let control = turn_ownership(OwnershipCheck::Prompt { owned: true, message: false, can_start: None });
    let plain = turn_ownership(OwnershipCheck::Prompt { owned: false, message: true, can_start: None });
    let retry = turn_ownership(OwnershipCheck::Reconcile { stale: true, configured: true, continuation: true });
    let other = turn_ownership(OwnershipCheck::Reconcile { stale: true, configured: true, continuation: false });
    let absent = turn_ownership(OwnershipCheck::Reconcile { stale: true, configured: false, continuation: true });
    let current = turn_ownership(OwnershipCheck::Reconcile { stale: false, configured: true, continuation: true });
    let missing = turn_ownership(OwnershipCheck::Readback { missing: true, terminal: false });
    let terminal = turn_ownership(OwnershipCheck::Readback { missing: false, terminal: true });
    let retained = turn_ownership(OwnershipCheck::Readback { missing: false, terminal: false });
    let write = turn_ownership(OwnershipCheck::Refusal { available: true });
    let wait = turn_ownership(OwnershipCheck::Refusal { available: false });
    let ghost exact = (step is RetryOwned ==> (check matches OwnershipCheck::Reconcile { stale, configured, continuation }
        && stale && configured && continuation)) && ledger is Ledger && personal is Ledger && owner is Acquire
        && prompt is CheckPrompt && busy is Cooldown && ready is Ready && control is Ready && plain is Ready
        && retry is RetryOwned && other is UseResult && absent is UseResult && current is UseResult
        && missing is Stop && terminal is Stop && retained is Pace && write is Write && wait is Wait;
    assert(exact); // checks turn_ownership_result with turn_client::check_turn_ownership in fenced_timeout::turn::ownership_retries_only_a_stale_continuation_and_paces_live_work
}

pub fn check_turn_reconcile_head(working: bool, external_wait: Option<bool>) {
    let open = turn_reconcile_head(working, external_wait);
    let no_policy = turn_reconcile_head(true, None);
    let resolved = turn_reconcile_head(true, Some(false));
    let pending = turn_reconcile_head(true, Some(true));
    let idle = turn_reconcile_head(false, None);
    let ghost exact = (open <==> working && (external_wait is None
        || (external_wait matches Some(waiting) && !waiting))) && no_policy && resolved && !pending && !idle;
    assert(exact); // checks turn_reconcile_head_result with turn_client::check_turn_reconcile_head in fenced_timeout::turn::reconcile_head_releases_streaming_only_after_external_approval
}

pub fn check_turn_acquisition(reply: AcquisitionReply, refusal: Option<&'static str>) {
    use AcquisitionReply::*;
    let step = turn_acquisition(reply, refusal);
    let granted = turn_acquisition(Granted, Some("specific"));
    let timeout = turn_acquisition(TimedOut, Some("specific"));
    let missing = turn_acquisition(Missing, None);
    let stale = turn_acquisition(Stale, None);
    let incompatible = turn_acquisition(Incompatible, None);
    let invalid = turn_acquisition(Invalid, None);
    let unavailable = turn_acquisition(Unavailable, None);
    let detailed = turn_acquisition(Missing, Some("specific"));
    let reason = turn_acquisition(Stale, Some("specific"));
    let ghost exact = (step is Owned <==> reply is Granted)
        && (reply is TimedOut ==> (step matches AcquisitionStep::Wait(code) && code@ == "ownership_timeout"@))
        && ((reply is Missing || reply is Stale || reply is Incompatible || reply is Invalid || reply is Unavailable)
            && refusal is Some ==> (step matches AcquisitionStep::Wait(code) && code@ == refusal.unwrap()@))
        && granted is Owned
        && (timeout matches AcquisitionStep::Wait(code) && code@ == "ownership_timeout"@)
        && (missing matches AcquisitionStep::Wait(code) && code@ == "no_local_owner"@)
        && (stale matches AcquisitionStep::Wait(code) && code@ == "stale_authority"@)
        && (incompatible matches AcquisitionStep::Wait(code) && code@ == "incompatible_protocol"@)
        && (invalid matches AcquisitionStep::Wait(code) && code@ == "invalid_ownership_record"@)
        && (unavailable matches AcquisitionStep::Wait(code) && code@ == "ownership_unavailable"@)
        && (detailed matches AcquisitionStep::Wait(code) && code@ == "specific"@)
        && (reason matches AcquisitionStep::Wait(code) && code@ == "specific"@);
    assert(exact); // checks turn_acquisition_result with turn_client::check_turn_acquisition in fenced_timeout::turn::acquisition_preserves_timeout_and_the_specific_refusal
}

pub fn check_turn_approval_wait(open: bool, operations: &[ApprovalWait]) {
    let waiting = turn_approval_wait(open, operations);
    let registered = ApprovalWait { started_at_ms: None, resolved: false };
    let done = ApprovalWait { started_at_ms: Some(2), resolved: true };
    let pending = ApprovalWait { started_at_ms: Some(4), resolved: false };
    let rows = [registered, done, pending];
    let active = turn_approval_wait(true, &rows);
    let single = [pending];
    let singleton = turn_approval_wait(true, &single);
    let closed = turn_approval_wait(false, &rows);
    let empty = turn_approval_wait(true, &[]);
    let prior = [registered, done];
    let resolved = turn_approval_wait(true, &prior);
    proof {
        assert(turn_waiting_at(rows@, 2));
        assert(turn_waiting_at(single@, 0));
        assert(exists |i: int| 0 <= i < single@.len() && #[trigger] turn_waiting_at(single@, i));
        assert(exists |i: int| 0 <= i < rows@.len() && #[trigger] turn_waiting_at(rows@, i));
        assert forall |i: int| 0 <= i < prior@.len() implies !#[trigger] turn_waiting_at(prior@, i) by {
            assert(i == 0 || i == 1);
        }
        if waiting {
            let i = choose |i: int| 0 <= i < operations@.len() && #[trigger] turn_waiting_at(operations@, i);
            assert(operations@[i].started_at_ms is Some && !operations@[i].resolved);
            assert(exists |j: int| 0 <= j < operations@.len() && (#[trigger] operations@[j]).started_at_ms is Some
                && !operations@[j].resolved);
        }
    }
    let ghost exact = (waiting ==> open && (exists |i: int| 0 <= i < operations@.len()
        && (#[trigger] operations@[i]).started_at_ms is Some && !operations@[i].resolved))
        && (open && (exists |i: int| 0 <= i < operations@.len() && #[trigger] turn_waiting_at(operations@, i))
            ==> waiting)
        && active && singleton && !closed && !empty && !resolved;
    assert(exact); // checks turn_approval_wait_result with turn_client::check_turn_approval_wait in fenced_timeout::turn::approval_wait_requires_an_open_turn_and_unresolved_started_work
}

pub fn check_turn_renew_schedule(observed: RenewalObservation) {
    let step = turn_renew_schedule(observed);
    let due = turn_renew_schedule(RenewalObservation::Wake { scheduled: 0, remaining: 0 });
    let ready = turn_renew_schedule(RenewalObservation::Wake { scheduled: 0, remaining: 5 });
    let tie = turn_renew_schedule(RenewalObservation::Wake { scheduled: 5, remaining: 5 });
    let sooner = turn_renew_schedule(RenewalObservation::Wake { scheduled: 3, remaining: 5 });
    let cutoff = turn_renew_schedule(RenewalObservation::Wake { scheduled: 5, remaining: 3 });
    let elapsed = turn_renew_schedule(RenewalObservation::Wake { scheduled: 5, remaining: 0 });
    let first = turn_renew_schedule(RenewalObservation::Confirmed { failures: 0 });
    let restored = turn_renew_schedule(RenewalObservation::Confirmed { failures: 4 });
    let timeout = turn_renew_schedule(RenewalObservation::Transient { reply: RenewReply::TimedOut });
    let unavailable = turn_renew_schedule(RenewalObservation::Transient { reply: RenewReply::Unavailable });
    let refusal = turn_renew_schedule(RenewalObservation::Transient { reply: RenewReply::Refused });
    let success = turn_renew_schedule(RenewalObservation::Transient { reply: RenewReply::Confirmed });
    let ghost exact = (step is SleepUntilScheduled ==> (observed matches RenewalObservation::Wake { scheduled, remaining }
        && scheduled > 0 && scheduled <= remaining))
        && (step matches RenewalAction::Recovered(count) ==> (observed matches RenewalObservation::Confirmed { failures }
            && count == failures && failures > 0))
        && due is Poll && ready is Poll && tie is SleepUntilScheduled
        && sooner is SleepUntilScheduled && cutoff is SleepUntilCutoff && elapsed is SleepUntilCutoff
        && first is Schedule && restored == RenewalAction::Recovered(4) && timeout is Timeout
        && unavailable is Unavailable && refusal is Stop && success is Stop;
    assert(exact); // checks turn_renew_schedule_result with turn_client::check_turn_renew_schedule in fenced_timeout::turn::renewal_wakes_at_the_earlier_cutoff_and_retains_failure_counts
}

pub fn check_turn_task(expected: &[TaskPart<'_>], proposed: &[TaskPart<'_>]) {
    let equal = turn_task_matches(expected, proposed);
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
    }
    let header = TaskPart::Header {
        task: "a", version: 1, turn: 7, verdict: "live", reason: None, history_incomplete: false,
    };
    let requirement = TaskPart::Requirement {
        id: "report", required: true, kind: "document", value: "a", revision: Some(2),
    };
    let step = TaskPart::Step { id: "a" };
    let delivery = TaskPart::Delivery { id: "report", answer: "a", delivery: "b", verified_at: "at" };
    let row = [header, requirement, step, delivery];
    let singleton = [header];
    let single = turn_task_matches(&singleton, &singleton);
    let same = turn_task_matches(&row, &row);
    let absent = turn_task_matches(&[], &[]);
    let missing = turn_task_matches(&row, &[]);
    let different = [header, TaskPart::Requirement {
        id: "report", required: true, kind: "document", value: "b", revision: Some(2),
    }, step, delivery];
    let replaced = turn_task_matches(&row, &different);
    let reordered = [header, step, requirement, delivery];
    let moved = turn_task_matches(&row, &reordered);
    let changed = [header, requirement, step, TaskPart::Delivery {
        id: "report", answer: "b", delivery: "b", verified_at: "at",
    }];
    let foreign = turn_task_matches(&row, &changed);
    proof {
        assert(turn_task_at(singleton@, singleton@, 0));
        assert forall |i: int| 0 <= i < row@.len() implies #[trigger] turn_task_at(row@, row@, i) by {
            assert(i == 0 || i == 1 || i == 2 || i == 3);
        }
        assert(!turn_task_at(row@, different@, 1));
        assert(!turn_task_at(row@, reordered@, 1));
        assert(!turn_task_at(row@, changed@, 3));
    }
    let different_task = [TaskPart::Header {
        task: "b", version: 1, turn: 7, verdict: "live", reason: None, history_incomplete: false,
    }];
    let different_step = [TaskPart::Step { id: "b" }];
    let different_key = [TaskPart::Delivery {
        id: "other", answer: "a", delivery: "b", verified_at: "at",
    }];
    let task_changed = turn_task_matches(&singleton, &different_task);
    let step_changed = turn_task_matches(&[step], &different_step);
    let key_changed = turn_task_matches(&[delivery], &different_key);
    proof {
        reveal_strlit("report");
        reveal_strlit("other");
        assert(!turn_task_at(singleton@, different_task@, 0));
        assert(!turn_task_at([step]@, different_step@, 0));
        assert(!turn_task_at([delivery]@, different_key@, 0));
    }
    let ghost exact = (equal <==> expected@.len() == proposed@.len()
        && (forall |i: int| 0 <= i < expected@.len() ==> #[trigger] turn_task_at(expected@, proposed@, i)))
        && !task_changed && !step_changed && !key_changed
        && single && same && absent && !missing && !replaced && !moved && !foreign;
    assert(exact); // checks turn_task_result with turn_client::check_turn_task in fenced_timeout::turn::task_binding_preserves_the_exact_requirements_and_delivery_evidence
}

pub fn check_turn_interrupt_evidence(evidence: InterruptEvidence<'_>) {
    use InterruptEvidence::*;
    use LedgerDelivery::*;
    let decision = turn_interrupt_evidence(evidence);
    let missed = turn_interrupt_evidence(Missed { completed: true, delivery: WriteConfirmed, active: None, turn: 4 });
    let active = turn_interrupt_evidence(Missed { completed: true, delivery: WriteConfirmed, active: Some(4), turn: 4 });
    let late = turn_interrupt_evidence(Missed { completed: true, delivery: RecoveryRequired, active: None, turn: 4 });
    let confirmed = turn_interrupt_evidence(Verified { missed: true, status: Some(FinishStatus::Completed) });
    let pending = turn_interrupt_evidence(Verified { missed: false, status: Some(FinishStatus::InProgress) });
    let wrong = turn_interrupt_evidence(Verified { missed: false, status: Some(FinishStatus::Completed) });
    let absent = turn_interrupt_evidence(Verified { missed: true, status: None });
    let claim = TurnClaim { agent: "a", command: "c", holder: "w", fence: 2 };
    let retained = DispatchStamp { sequence: 6, turn: 4, generation: 3, fenced_at: "a", delivery: DispatchFenced };
    let operation = DispatchStamp { sequence: 6, turn: 4, generation: 3, fenced_at: "a", delivery: RecoveryRequired };
    let at_cutoff = turn_interrupt_evidence(Ended {
        interrupt: true, operation, retained, observed: RecoveryRequired, target: Some(4),
        status: FinishStatus::InProgress, failure: false, observation: Some(DispatchFenced),
        lease: claim, claim, now: Some(10), expiry: Some(10), ready: true, active: None,
        runtime: Some(3), turn: Some(4),
    });
    let before = turn_interrupt_evidence(Ended {
        interrupt: true, operation, retained, observed: RecoveryRequired, target: Some(4),
        status: FinishStatus::InProgress, failure: false, observation: Some(DispatchFenced),
        lease: claim, claim, now: Some(9), expiry: Some(10), ready: true, active: None,
        runtime: Some(3), turn: Some(4),
    });
    let ghost exact = (decision <==> match evidence {
        Missed { completed, delivery, active, turn } => completed && delivery is WriteConfirmed && active != Some(turn),
        Ended {
            interrupt, operation, retained, observed, target, status, failure, observation,
            lease, claim, now, expiry, ready, active, runtime, turn,
        } => interrupt && (observed is DispatchFenced || observed is RecoveryRequired)
            && operation.delivery == observed && retained.delivery is DispatchFenced
            && operation.sequence == retained.sequence && operation.turn == retained.turn
            && operation.generation == retained.generation && operation.fenced_at@ == retained.fenced_at@
            && target == Some(retained.turn) && status is InProgress && !failure
            && (observation is None || observation == Some(DispatchFenced) || observation == Some(observed))
            && lease.command@ == claim.command@ && lease.agent@ == claim.agent@
            && lease.fence == claim.fence && lease.holder@ == claim.holder@
            && now is Some && expiry is Some && now.unwrap() >= expiry.unwrap()
            && ready && active is None && runtime == Some(retained.generation) && turn == Some(retained.turn),
        Verified { missed, status } => (missed && status == Some(FinishStatus::Completed))
            || (!missed && status == Some(FinishStatus::InProgress)),
    }) && missed && !active && !late && confirmed && pending && !wrong && !absent && at_cutoff && !before;
    assert(exact); // checks turn_interrupt_evidence_result with turn_client::check_turn_interrupt_evidence in fenced_timeout::turn::interrupt_cutoff_requires_the_original_write_and_expired_lease
}

pub fn check_turn_deferred(attempts: usize) {
    use DeferredAction::*;
    use DeferredSource::*;
    let live = TurnClock { now: Some(9), deadline: Some(10) };
    let expired = TurnClock { now: Some(10), deadline: Some(10) };
    let revoked = turn_deferred(Retry {
        allowed: false, clock: expired, stopping: true, ready: false, active: Some(1),
        attempts: 256, limit: 256, dispatch: false,
    });
    let timeout = turn_deferred(Retry {
        allowed: true, clock: expired, stopping: true, ready: false, active: Some(1),
        attempts: 256, limit: 256, dispatch: false,
    });
    let stopped = turn_deferred(Retry {
        allowed: true, clock: live, stopping: true, ready: true, active: None,
        attempts: 256, limit: 256, dispatch: false,
    });
    let full = turn_deferred(Retry {
        allowed: true, clock: live, stopping: false, ready: true, active: None,
        attempts: 256, limit: 256, dispatch: false,
    });
    let missing = turn_deferred(Retry {
        allowed: true, clock: live, stopping: false, ready: true, active: None,
        attempts: 0, limit: 256, dispatch: false,
    });
    let next = turn_deferred(Retry {
        allowed: true, clock: live, stopping: false, ready: true, active: None,
        attempts, limit: 256, dispatch: true,
    });
    let fresh = turn_deferred(Remaining { retry: Some(10), now: Some(9) });
    let due = turn_deferred(Remaining { retry: Some(10), now: Some(10) });
    let absent = turn_deferred(Remaining { retry: Some(10), now: None });
    let past = turn_deferred(Remaining { retry: Some(9), now: Some(10) });
    let no_retry = turn_deferred(Remaining { retry: None, now: Some(10) });
    let no_clock = turn_deferred(Retry {
        allowed: true, clock: TurnClock { now: None, deadline: Some(10) },
        stopping: false, ready: true, active: None, attempts: 0, limit: 256, dispatch: true,
    });
    let no_deadline = turn_deferred(Retry {
        allowed: true, clock: TurnClock { now: Some(10), deadline: None },
        stopping: false, ready: true, active: None, attempts: 0, limit: 256, dispatch: true,
    });
    let busy = turn_deferred(Retry {
        allowed: true, clock: live, stopping: false, ready: true, active: Some(1),
        attempts: 0, limit: 256, dispatch: true,
    });
    let unavailable = turn_deferred(Retry {
        allowed: true, clock: live, stopping: false, ready: false, active: None,
        attempts: 0, limit: 256, dispatch: true,
    });
    let ghost exact = revoked is Revoked && timeout is Expired && stopped is AgentUnavailable
        && busy is AgentUnavailable && unavailable is AgentUnavailable
        && no_clock == Requeue(2) && no_deadline == Requeue(2) && no_retry == Wait(0) && past == Wait(0)
        && full is AuthorityUnavailable && missing is Corrupt && fresh == Wait(1)
        && due == Wait(0) && absent == Wait(0)
        && (attempts == 0 ==> next == Requeue(2)) && (attempts == 1 ==> next == Requeue(4))
        && (attempts == 2 ==> next == Requeue(8)) && (attempts == 3 ==> next == Requeue(16))
        && (attempts == 4 ==> next == Requeue(32)) && (attempts == 5 ==> next == Requeue(64))
        && (attempts == 6 ==> next == Requeue(128))
        && (7 <= attempts < 256 ==> next == Requeue(256)) && (attempts >= 256 ==> next is AuthorityUnavailable);
    assert(exact); // checks turn_deferred_result with turn_client::check_turn_deferred in fenced_timeout::turn::deferred_source_keeps_first_refusal_and_bounded_retry_delay
}

pub fn check_turn_worker(code: u8) {
    use WorkerCheck::*;
    use WorkerStep::*;
    let clock = TurnClock { now: Some(10), deadline: Some(11) };
    let pickup = turn_worker::<u8>(Pickup { interrupt: true, status: FinishStatus::Queued,
        dispatch: false, lease: Some(10), clock });
    let stale = turn_worker::<u8>(Pickup { interrupt: true, status: FinishStatus::Queued,
        dispatch: false, lease: Some(11), clock });
    let expired = turn_worker::<u8>(Pickup { interrupt: true, status: FinishStatus::Queued,
        dispatch: false, lease: None, clock: TurnClock { now: Some(10), deadline: Some(10) } });
    let ordinary = turn_worker::<u8>(Pickup { interrupt: false, status: FinishStatus::Queued,
        dispatch: false, lease: None, clock });
    let missing = turn_worker::<u8>(Missing { funding: true });
    let absent = turn_worker::<u8>(Missing { funding: false });
    let same = turn_worker::<u8>(Identity { expected: "a", observed: "a" });
    let terminal = turn_worker::<u8>(Retained { status: FinishStatus::Completed, dispatch: true });
    let dispatched = turn_worker::<u8>(Retained { status: FinishStatus::InProgress, dispatch: true });
    let queued = turn_worker::<u8>(Retained { status: FinishStatus::Queued, dispatch: false });
    let delay = turn_worker::<u8>(Deferred { delay: 2, expired: false });
    let due = turn_worker::<u8>(Deferred { delay: 2, expired: true });
    let eligible = turn_worker::<u8>(Awaiting { status: FinishStatus::Queued, dispatch: false,
        lease: Some(10), now: Some(10) });
    let held = turn_worker::<u8>(Awaiting { status: FinishStatus::Queued, dispatch: false,
        lease: Some(11), now: Some(10) });
    let owner = turn_worker::<u8>(Owner { followup: false, interrupt: true, expired: false, configured: true });
    let unowned = turn_worker::<u8>(Owner { followup: true, interrupt: false, expired: false, configured: false });
    let deferred = turn_worker::<u8>(Adoption { ready: true, deferred: true });
    let available = turn_worker::<u8>(Adoption { ready: true, deferred: false });
    let timeout = turn_worker::<u8>(Readiness { expired: true });
    let authorize = turn_worker::<u8>(Readiness { expired: false });
    let ready = turn_worker::<u8>(Checked { reply: WorkerReadiness::Ready });
    let prepare = turn_worker::<u8>(Checked { reply: WorkerReadiness::NeedsPreparation });
    let wait = turn_worker::<u8>(Checked { reply: WorkerReadiness::WaitingForActiveTurn });
    let attach = turn_worker::<u8>(Checked { reply: WorkerReadiness::WaitingForAttachment });
    let retry = turn_worker::<u8>(Checked { reply: WorkerReadiness::Retry });
    let reject = turn_worker(Checked { reply: WorkerReadiness::Reject(code) });
    let revival = turn_worker::<u8>(Authority { revival: true });
    let execute = turn_worker::<u8>(Authority { revival: false });
    let scope = turn_worker::<u8>(Scope { available: true });
    let blocked = turn_worker::<u8>(Scope { available: false });
    let foreign = turn_worker::<u8>(Identity { expected: "a", observed: "b" });
    let nonqueued = turn_worker::<u8>(Pickup { interrupt: true, status: FinishStatus::Failed,
        dispatch: false, lease: None, clock });
    let published = turn_worker::<u8>(Pickup { interrupt: true, status: FinishStatus::Queued,
        dispatch: true, lease: None, clock });
    let no_time = turn_worker::<u8>(Pickup { interrupt: true, status: FinishStatus::Queued,
        dispatch: false, lease: Some(11), clock: TurnClock { now: None, deadline: Some(10) } });
    let no_deadline = turn_worker::<u8>(Pickup { interrupt: true, status: FinishStatus::Queued,
        dispatch: false, lease: None, clock: TurnClock { now: Some(10), deadline: None } });
    let failed = turn_worker::<u8>(Retained { status: FinishStatus::Failed, dispatch: true });
    let cancelled = turn_worker::<u8>(Retained { status: FinishStatus::Cancelled, dispatch: false });
    let immediate = turn_worker::<u8>(Deferred { delay: 0, expired: false });
    let closed = turn_worker::<u8>(Awaiting { status: FinishStatus::Cancelled, dispatch: false,
        lease: None, now: Some(10) });
    let sent = turn_worker::<u8>(Awaiting { status: FinishStatus::Queued, dispatch: true,
        lease: None, now: Some(10) });
    let followup = turn_worker::<u8>(Owner { followup: true, interrupt: false, expired: false, configured: true });
    let expired_owner = turn_worker::<u8>(Owner { followup: true, interrupt: false, expired: true, configured: true });
    let unavailable = turn_worker::<u8>(Adoption { ready: false, deferred: false });
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let ghost exact = pickup is UsePickup && stale is Read && expired is Read && ordinary is Read
        && foreign is Corrupt && nonqueued is Read && published is Read
        && no_time is UsePickup && no_deadline is UsePickup && failed is Terminal && cancelled is Terminal
        && immediate is CheckClaim && closed is Stop && sent is Stop && followup is InspectOwner
        && expired_owner is CheckReadiness && unavailable is Cooldown
        && missing is RecheckFunding && absent is Stop && same is Funding
        && terminal is Terminal && dispatched is Reconcile && queued is CheckDelay
        && delay == Wait(2) && due is CheckClaim && eligible is CheckOwner && held is Stop
        && owner is InspectOwner && unowned is CheckReadiness && deferred is Cooldown && available is CheckLocal
        && timeout is Timeout && authorize is Authorize && ready is Acquire && prepare is Prepare
        && wait is WaitForTurn && attach is WaitForTurn && retry is Retry && reject == Reject(code)
        && revival is Corrupt && execute is Acquire && scope is Drive && blocked is Cooldown;
    assert(exact); // checks turn_worker_result with turn_client::check_turn_worker in fenced_timeout::turn::worker_rechecks_pickup_custody_and_preserves_readiness_order
}

/// The same inputs have one answer.
proof fn turn_readback_has_one_answer<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    pair: ReadbackPair<'a, T>, equal: F, one: bool, other: bool,
)
    requires
        turn_readback_single_answer(pair, equal),
        turn_readback_result(pair, equal, one),
        turn_readback_result(pair, equal, other),
    ensures
        one == other,
{
}

pub fn check_turn_readback<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    pair: ReadbackPair<'a, T>, equal: F,
)
    requires turn_readback_single_answer(pair, equal),
{
    let ghost original_pair = pair;
    let matches = turn_readback(pair, equal);
    let ghost exact = match original_pair {
        ReadbackPair::Receipt {
            original, observed, admitted, actual_admission, order, actual_order, cursor, actual_cursor,
        } => matches <==> order == actual_order && cursor == actual_cursor && admitted@ == actual_admission@
            && equal.ensures((original, observed), true),
        ReadbackPair::Command {
            original, observed, key, actual_key, revision, actual_revision, target, actual_target,
        } => matches <==> revision == actual_revision && target == actual_target && key@ == actual_key@
            && equal.ensures((original, observed), true),
    };
    assert(exact); // checks turn_readback_result with turn_client::check_turn_readback in fenced_timeout::turn::readback_requires_the_original_receipt_and_entire_command
}

pub fn check_turn_verification(facts: Verification<'_>) {
    use Verification::*;
    use VerificationStep::*;
    let action = turn_verification(facts);
    let ordinary = turn_verification(Prefix { message: true, first: false, sequence: 3, turn: 4 });
    let trigger = turn_verification(Prefix { message: true, first: true, sequence: 3, turn: 4 });
    let overflow = turn_verification(Prefix { message: true, first: false, sequence: u64::MAX, turn: 0 });
    let underflow = turn_verification(Prefix { message: true, first: false, sequence: 0, turn: 1 });
    let key = EvidenceKey {
        claim: TurnClaim { agent: "a", command: "c", holder: "w", fence: 2 },
        dispatch: Some(DispatchStamp {
            sequence: 3, turn: 4, generation: 1, fenced_at: "at", delivery: LedgerDelivery::DispatchFenced,
        }),
    };
    let complete = turn_verification(Status {
        agent: "a", last: 6, cursor: 6, fence_seen: true, turn_seen: true,
        expected: key, observed: Some(key), previous: Some(6), deferred: false,
    });
    let control = turn_verification(Prefix { message: false, first: false, sequence: 3, turn: 4 });
    let nonadjacent = turn_verification(Prefix { message: true, first: false, sequence: 3, turn: 5 });
    let deferred = turn_verification(Status {
        agent: "a", last: 6, cursor: 6, fence_seen: true, turn_seen: true,
        expected: key, observed: Some(key), previous: Some(6), deferred: true,
    });
    let later = turn_verification(Status {
        agent: "a", last: 6, cursor: 6, fence_seen: true, turn_seen: true,
        expected: key, observed: Some(key), previous: Some(7), deferred: false,
    });
    let terminal = turn_verification(Terminal {
        status: FinishStatus::Failed, stored: FinishStatus::Failed,
        failure: Some((1, "at")), recorded: Some((1, "at")),
        delivery: LedgerDelivery::RuntimeLost, observation: Some(LedgerDelivery::RuntimeLost),
    });
    let wrong = turn_verification(Terminal {
        status: FinishStatus::Failed, stored: FinishStatus::Failed,
        failure: Some((1, "at")), recorded: Some((2, "at")),
        delivery: LedgerDelivery::RuntimeLost, observation: Some(LedgerDelivery::RuntimeLost),
    });
    let missing = turn_verification(Terminal {
        status: FinishStatus::Completed, stored: FinishStatus::Completed,
        failure: None, recorded: None, delivery: LedgerDelivery::WriteConfirmed, observation: None,
    });
    let retained = turn_verification(Pending { status: FinishStatus::Completed });
    let apply = turn_verification(Pending { status: FinishStatus::InProgress });
    let ghost valid = facts matches Status {
        agent, last, cursor, fence_seen, turn_seen, expected, observed, previous, deferred,
    } && agent@ == expected.claim.agent@ && last == cursor && fence_seen && turn_seen && !deferred
        && (previous is None || previous.unwrap() <= cursor)
        && exact_evidence_key(expected, observed);
    let ghost terminal_exact = facts matches Terminal { status, stored, failure, recorded, delivery, observation }
        && (status is Completed || status is Failed || status is Cancelled) && stored == status
        && observation == Some(delivery) && ((failure is None && recorded is None)
            || (failure matches Some((code, stamp)) && recorded matches Some((other, at))
                && code == other && stamp@ == at@));
    let ghost retain_exact = facts matches Pending { status } && status is Completed;
    let ghost exact = (action is Verified <==> valid) && (action is Match <==> terminal_exact)
        && (action is Retain <==> retain_exact)
        && control is Invalid && nonadjacent is Invalid && ordinary == Start(2) && trigger is Invalid && overflow is Invalid && underflow is Corrupt
        && complete is Verified && deferred is Corrupt && later is Corrupt
        && terminal is Match && wrong is Mismatch && missing is Mismatch && retained is Retain && apply is Apply;
    assert(exact); // checks turn_verification_result with turn_client::check_turn_verification in fenced_timeout::turn::verified_observations_preserve_exact_failure_and_stream_custody
}

pub fn check_turn_profile(expected: TurnProfile<'_>, observed: TurnProfile<'_>) {
    let equal = turn_profile(expected, observed);
    let skill = ProfileSkill { source: 0, id: "skill", version: Some("a") };
    let skills = [skill];
    let profile = TurnProfile {
        id: "agent", revision: 1, digest: "digest", isolated: true, model: Some("model"),
        effort: 3, permission: 0, prompt: "text", skills: &skills,
    };
    let same = turn_profile(profile, profile);
    let absent = turn_profile(profile, TurnProfile { model: None, ..profile });
    let changed = turn_profile(profile, TurnProfile { permission: 1, ..profile });
    let missing = turn_profile(profile, TurnProfile { skills: &[], ..profile });
    let other = [ProfileSkill { version: Some("b"), ..skill }];
    let version = turn_profile(profile, TurnProfile { skills: &other, ..profile });
    let reordered = [ProfileSkill { id: "other", ..skill }];
    let replaced = turn_profile(profile, TurnProfile { skills: &reordered, ..profile });
    let second = ProfileSkill { source: 0, id: "other", version: None };
    let ordered = [skill, second];
    let reversed = [second, skill];
    let pair = TurnProfile { skills: &ordered, ..profile };
    let moved = turn_profile(pair, TurnProfile { skills: &reversed, ..profile });
    let source_drift = [ProfileSkill { source: 1, ..skill }, second];
    let source = turn_profile(pair, TurnProfile { skills: &source_drift, ..profile });
    let missing_version = [ProfileSkill { version: None, ..skill }, second];
    let omitted = turn_profile(pair, TurnProfile { skills: &missing_version, ..profile });
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        reveal_strlit("skill");
        reveal_strlit("other");
        assert(turn_profile_skill(profile, profile, 0));
        assert(!turn_profile_skill(profile, TurnProfile { skills: &other, ..profile }, 0));
        assert(!turn_profile_skill(profile, TurnProfile { skills: &reordered, ..profile }, 0));
        assert(!turn_profile_skill(pair, TurnProfile { skills: &reversed, ..profile }, 0));
        assert(!turn_profile_skill(pair, TurnProfile { skills: &source_drift, ..profile }, 0));
        assert(!turn_profile_skill(pair, TurnProfile { skills: &missing_version, ..profile }, 0));
    }
    let ghost models = (expected.model is None && observed.model is None)
        || (expected.model matches Some(a) && observed.model matches Some(b) && a@ == b@);
    let ghost exact = (equal <==> models && expected.id@ == observed.id@ && expected.revision == observed.revision
        && expected.digest@ == observed.digest@ && expected.isolated == observed.isolated
        && expected.effort == observed.effort && expected.permission == observed.permission
        && expected.prompt@ == observed.prompt@ && expected.skills@.len() == observed.skills@.len()
        && (forall |i: int| 0 <= i < expected.skills@.len() ==> #[trigger] turn_profile_skill(expected, observed, i)))
        && same && !absent && !changed && !missing && !version && !replaced
        && !moved && !source && !omitted;
    assert(exact); // checks turn_profile_result with turn_client::check_turn_profile in fenced_timeout::turn::pinned_profile_includes_ordered_skills_and_original_content
}

pub fn check_turn_execution_proof(facts: ExecutionProof<'_>) {
    use ExecutionProof::*;
    let allowed = turn_execution_proof(facts);
    let ordinary = Actor {
        valid: true, api: true, ui: false, sandbox: true, binding_only: false, binding: false,
        subject: Some("a"), caller: "a", delegated: false, delegation_authority: false,
    };
    let direct = turn_execution_proof(ordinary);
    let binding = turn_execution_proof(Actor {
        valid: true, api: true, ui: false, sandbox: false, binding_only: true, binding: true,
        subject: Some("a"), caller: "a", delegated: false, delegation_authority: false,
    });
    let ui = turn_execution_proof(Actor {
        valid: true, api: false, ui: true, sandbox: false, binding_only: true, binding: true,
        subject: Some("a"), caller: "a", delegated: false, delegation_authority: false,
    });
    let delegated = turn_execution_proof(Actor {
        valid: true, api: true, ui: false, sandbox: true, binding_only: false, binding: false,
        subject: Some("a"), caller: "a", delegated: true, delegation_authority: false,
    });
    let valid_delegate = turn_execution_proof(Actor {
        valid: true, api: true, ui: false, sandbox: true, binding_only: false, binding: false,
        subject: Some("a"), caller: "a", delegated: true, delegation_authority: true,
    });
    let absent = turn_execution_proof(Actor {
        valid: true, api: true, ui: false, sandbox: true, binding_only: false, binding: false,
        subject: None, caller: "a", delegated: false, delegation_authority: false,
    });
    let person = TurnOwner::Person("a");
    let organization = TurnOwner::Organization("a");
    let personal = turn_execution_proof(Personal { owner: person, caller: "a", delegated: false });
    let foreign = turn_execution_proof(Personal { owner: organization, caller: "a", delegated: false });
    let service = turn_execution_proof(Personal { owner: person, caller: "a", delegated: true });
    let different = turn_execution_proof(Owner { scope: organization, envelope: person });
    let same = turn_execution_proof(Owner { scope: organization, envelope: organization });
    let grant = turn_execution_proof(Grant { admits: false, interrupts: true });
    let interrupt = turn_execution_proof(Guild { valid: true, launch: true, message: false, interrupt: true });
    let unrelated = turn_execution_proof(Guild { valid: true, launch: true, message: false, interrupt: false });
    let proof = turn_execution_proof(Binding { proof: true, binding: true, launch: false, guild: true });
    let missing = turn_execution_proof(Binding { proof: false, binding: true, launch: false, guild: false });
    let substitute = turn_execution_proof(Binding { proof: false, binding: false, launch: true, guild: false });
    let ghost exact = (allowed <==> match facts {
        Actor { valid, api, ui, sandbox, binding_only, binding, subject, caller, delegated, delegation_authority } =>
            (subject matches Some(id) && id@ == caller@)
                && valid && (api || ui) && (sandbox || (binding_only && binding && api))
                && (delegated ==> api && delegation_authority),
        Personal { owner, caller, delegated } => owner matches TurnOwner::Person(id) && id@ == caller@ && !delegated,
        Guild { valid, launch, message, interrupt } => valid && launch && (message || interrupt),
        Grant { admits, interrupts } => admits || interrupts,
        Owner { scope, envelope } =>
            (scope matches TurnOwner::Person(left) && envelope matches TurnOwner::Person(right) && left@ == right@)
                || (scope matches TurnOwner::Organization(left) && envelope matches TurnOwner::Organization(right)
                    && left@ == right@),
        Binding { proof, binding, launch, guild } => proof || (!binding && launch == guild),
    }) && direct && binding && !ui && !delegated && valid_delegate && !absent
        && personal && !foreign && !service && !different && same && grant && interrupt && !unrelated
        && proof && !missing && !substitute;
    assert(exact); // checks turn_execution_proof_result with turn_client::check_turn_execution_proof in fenced_timeout::turn::execution_authority_keeps_actor_owner_and_grant_distinct
}

pub fn check_turn_timeout_open(disposition: ApprovalDisposition) {
    use ApprovalDisposition::*;
    let open = turn_timeout_open(disposition);
    let dormant = turn_timeout_open(Dormant);
    let armed = turn_timeout_open(Armed);
    let terminal = turn_timeout_open(Terminal);
    let superseded = turn_timeout_open(Superseded);
    let ghost exact = (open <==> disposition is Dormant || disposition is Armed)
        && dormant && armed && !terminal && !superseded;
    assert(exact); // checks turn_timeout_open_result with turn_client::check_turn_timeout_open in fenced_timeout::turn::approval_timeout_is_open_only_when_dormant_or_armed
}

pub fn check_turn_retained_work(work: RetainedWork<'_>) {
    let valid = turn_retained_work(work);
    let claim = RetainedClaim { identity: TurnClaim { agent: "a", command: "c", holder: "w", fence: 1 },
        holder_has_text: true };
    let dispatch = RetainedDispatch { claim, sequence: 3, turn: 4, generation: 2, timestamp: Some(10) };
    let exact = RetainedWork { agent: "a", command: "c", status: FinishStatus::InProgress, observation: Some(3),
        lease: Some((claim, Some(12))), dispatch: Some(dispatch), failure: None };
    let same = turn_retained_work(exact);
    let early = turn_retained_work(RetainedWork { observation: Some(2), ..exact });
    let no_dispatch = turn_retained_work(RetainedWork { dispatch: None, ..exact });
    let queued = turn_retained_work(RetainedWork { status: FinishStatus::Queued, ..exact });
    let terminal = turn_retained_work(RetainedWork { status: FinishStatus::Failed, ..exact });
    let failed = turn_retained_work(RetainedWork { status: FinishStatus::Failed, lease: None, failure: Some(Some(10)), ..exact });
    let unreadable = turn_retained_work(RetainedWork { lease: None, failure: Some(None), ..exact });
    let foreign = turn_retained_work(RetainedWork { lease: Some((RetainedClaim {
        identity: TurnClaim { command: "x", ..claim.identity }, ..claim
    }, Some(12))), ..exact });
    proof { reveal_strlit("c"); reveal_strlit("x"); }
    let ghost ordered = work.observation is None || (work.observation matches Some(cursor)
        && work.dispatch matches Some(dispatch) && cursor >= dispatch.sequence);
    let ghost held = work.lease is None || (work.lease matches Some((claim, expiry))
        && expiry is Some && !(work.status is Completed || work.status is Failed || work.status is Cancelled)
        && claim.identity.agent@ == work.agent@ && claim.identity.command@ == work.command@
        && claim.identity.fence > 0 && claim.holder_has_text);
    let ghost sent = work.dispatch is None || (work.dispatch matches Some(item)
        && item.claim.identity.agent@ == work.agent@ && item.claim.identity.command@ == work.command@
        && item.claim.identity.fence > 0 && item.claim.holder_has_text
        && item.sequence > 0 && item.turn > 0 && item.generation > 0 && item.timestamp is Some);
    let ghost exact = (valid <==> ordered && held && sent
        && (work.failure is None || work.failure.unwrap() is Some)
        && (work.status is Queued ==> work.dispatch is None && work.failure is None))
        && same && !early && !no_dispatch && !queued && !terminal && failed && !unreadable && !foreign;
    assert(exact); // checks turn_retained_work_result with turn_client::check_turn_retained_work in fenced_timeout::turn::retained_work_refuses_inconsistent_custody_and_observation
}

pub fn check_turn_attempt_history(history: AttemptHistory<'_>) {
    let valid = turn_attempt_history(history);
    let row = RetainedAttempt {
        claim: TurnClaim { agent: "a", command: "c", holder: "w", fence: 1 },
        generation: 2, delivery: LedgerDelivery::DispatchFenced,
        operation: 3, turn: 4, cursor: 5, fingerprint: "hash",
        fenced_at: Some(10), failed_at: Some(10), retry_at: Some(310),
    };
    let rows = [row];
    let exact = AttemptHistory { agent: "a", command: "c", fingerprint: "hash",
        limit: 1, continuation: true, attempts: &rows, current_operation: Some(6) };
    let accepted = turn_attempt_history(exact);
    let no_source = turn_attempt_history(AttemptHistory { continuation: false, ..exact });
    let overflow = [RetainedAttempt { operation: u64::MAX, turn: 0, ..row }];
    let invalid = turn_attempt_history(AttemptHistory { attempts: &overflow, ..exact });
    let cutoff = turn_attempt_history(AttemptHistory { current_operation: Some(5), ..exact });
    let after = [RetainedAttempt { retry_at: Some(311), ..row }];
    let late = turn_attempt_history(AttemptHistory { attempts: &after, ..exact });
    let empty = turn_attempt_history(AttemptHistory { attempts: &[], continuation: false, ..exact });
    proof {
        reveal_strlit("w");
        assert(turn_retained_attempt(exact, 0));
        assert(!turn_retained_attempt(AttemptHistory { attempts: &overflow, ..exact }, 0));
        assert(!turn_retained_attempt(AttemptHistory { attempts: &after, ..exact }, 0));
    }
    let ghost exact_result = (valid <==> history.attempts@.len() <= history.limit
        && (history.continuation || history.attempts@.len() == 0)
        && (forall |i: int| 0 <= i < history.attempts@.len() ==> #[trigger] turn_retained_attempt(history, i))
        && (history.current_operation is None
            || history.current_operation.unwrap() > attempt_predecessor(history, history.attempts@.len() as int)))
        && accepted && !no_source && !invalid && !cutoff && !late && empty;
    assert(exact_result); // checks turn_attempt_history_result with turn_client::check_turn_attempt_history in fenced_timeout::turn::retained_attempts_preserve_monotonic_original_positions_and_retry_window
}

pub fn check_turn_retained_record(key: &[u8], revision: u64, admission: Option<u64>, deadline: Option<u64>, source_expiry: Option<u64>) {
    use RetainedRecord::*;
    let valid = turn_retained_record(Lifetime { key, revision, admission, deadline, source_expiry });
    let header = turn_retained_record(Envelope {
        schema: 1, expected_schema: 1, command: "c", agent: "a",
        correlation_len: 256, correlation_has_text: true, authority_has_text: true,
        policy: 1, grant: None, replay_principal: true,
    });
    let revision_drift = turn_retained_record(Envelope {
        schema: 1, expected_schema: 1, command: "c", agent: "a",
        correlation_len: 256, correlation_has_text: true, authority_has_text: true,
        policy: 1, grant: Some(0), replay_principal: true,
    });
    let provenance = turn_retained_record(Continuation {
        valid: true, grant: Some(2), binding_generation: 2, binding_authority: true,
        command: Some(RetainedMessage { append: true, external_event: false, has_metadata: false }),
    });
    let foreign = turn_retained_record(Continuation {
        valid: true, grant: Some(3), binding_generation: 2, binding_authority: true,
        command: Some(RetainedMessage { append: true, external_event: false, has_metadata: false }),
    });
    let message = turn_retained_record(Receipt { order: 1, admission: Some(1), message: true, response: Some("id") });
    let control = turn_retained_record(Receipt { order: 1, admission: Some(1), message: false, response: None });
    let missing = turn_retained_record(Receipt { order: 1, admission: Some(1), message: true, response: None });
    let fingerprint = turn_retained_record(Fingerprint { stored: "a", canonical: "a" });
    let changed = turn_retained_record(Fingerprint { stored: "a", canonical: "b" });
    proof { reveal_strlit("a"); reveal_strlit("b"); reveal_strlit("c"); reveal_strlit("id"); }
    let ghost ordered = admission matches Some(start) && deadline matches Some(end) && start < end
        && (source_expiry is None || (source_expiry matches Some(source)
            && end <= source && end as int - start as int <= 86_400));
    let ghost exact = (valid <==> ordered && key@.len() == 64 && revision > 0
        && (forall |i: int| 0 <= i < key@.len() ==> #[trigger] retained_key_byte(key@[i])))
        && header && !revision_drift && provenance && !foreign && message && control && !missing
        && fingerprint && !changed;
    assert(exact); // checks turn_retained_record_result with turn_client::check_turn_retained_record in fenced_timeout::turn::retained_record_preserves_exact_header_and_source_lifetime
}

pub fn check_turn_execution(check: TurnExecution<'_>) {
    use TurnExecution::*;
    use TurnExecutionStep::*;
    let step = turn_execution(check);
    let checkpoint = turn_execution(Parent { checkpoint: true, claimed: true, phase: TurnParentPhase::Other, operation: None });
    let not_active = turn_execution(Parent { checkpoint: false, claimed: true, phase: TurnParentPhase::Paused, operation: None });
    let queued = turn_execution(Parent { checkpoint: false, claimed: false, phase: TurnParentPhase::Paused, operation: None });
    let read = turn_execution(Parent { checkpoint: false, claimed: false, phase: TurnParentPhase::Transition, operation: None });
    let absent = turn_execution(Parent { checkpoint: false, claimed: false, phase: TurnParentPhase::Transition, operation: Some(false) });
    let exists = turn_execution(Parent { checkpoint: false, claimed: false, phase: TurnParentPhase::Transition, operation: Some(true) });
    let parent = turn_execution(ParentIdentity { agent_parent: "parent", agent_owner: "owner", parent: Some(("parent", "owner")) });
    let drift = turn_execution(ParentIdentity { agent_parent: "parent", agent_owner: "owner", parent: Some(("owner", "parent")) });
    let reserved = turn_execution(First { delivery: Some(FirstSend::WriteConfirmed), dispatch_only: false });
    let settled = turn_execution(First { delivery: Some(FirstSend::WriteConfirmed), dispatch_only: true });
    let installing = turn_execution(Dispatch { installing: true, delivery: Some((LedgerDelivery::DispatchFenced, 7)) });
    let fenced = turn_execution(Dispatch { installing: false, delivery: Some((LedgerDelivery::DispatchFenced, 7)) });
    let recovery = turn_execution(Dispatch { installing: false, delivery: Some((LedgerDelivery::RecoveryRequired, 8)) });
    let status = turn_execution(Active { permitted: false, turn: Some(9) });
    let zero = turn_execution(Active { permitted: true, turn: Some(0) });
    let active = turn_execution(Active { permitted: true, turn: Some(9) });
    let older = turn_execution(Predecessor { expected: Some(4), observed: Some(5) });
    let new = turn_execution(Predecessor { expected: None, observed: None });
    let missing = turn_execution(Runtime { conversation: None, generation: None });
    let blank = turn_execution(Runtime { conversation: Some(RuntimeConversation { id: " ", has_text: false }), generation: Some(3) });
    let conversation = Some(RuntimeConversation { id: " retained ", has_text: true });
    let generation = turn_execution(Runtime { conversation, generation: Some(0) });
    let target = turn_execution(Runtime { conversation, generation: Some(3) });
    let claimed = turn_execution(Attachment { claimed: true, reply: AttachmentReply::NotFound });
    let stale = turn_execution(Attachment { claimed: true, reply: AttachmentReply::StaleGeneration });
    let direct = turn_execution(Attachment { claimed: false, reply: AttachmentReply::NotFound });
    let failed = turn_execution(Attachment { claimed: true, reply: AttachmentReply::Unavailable });
    let message = turn_execution(Message { phase: PromptPhase::Ready, queues: false, funded: true, metadata: true, task: true });
    let funding = turn_execution(Message { phase: PromptPhase::Paused, queues: false, funded: true, metadata: true, task: true });
    let metadata = turn_execution(Message { phase: PromptPhase::Ready, queues: true, funded: false, metadata: true, task: false });
    let task = turn_execution(Message { phase: PromptPhase::Paused, queues: false, funded: false, metadata: false, task: true });
    let ordinary = turn_execution(Prompt { phase: PromptPhase::Paused, linear: false });
    let linear = turn_execution(Prompt { phase: PromptPhase::Paused, linear: true });
    let retry = turn_execution(BindReply { conflict: true });
    let refuse = turn_execution(BindReply { conflict: false });
    proof { reveal_strlit("parent"); reveal_strlit("owner"); reveal_strlit(" retained "); }
    let ghost recover = check matches Attachment { claimed, reply }
        && claimed && (reply is NotFound || reply is StaleGeneration);
    let ghost exact = (step is RecoverAttachment <==> recover) && checkpoint is Checkpoint && not_active is Status && queued is Queue && read is ReadOperation
        && absent is CorruptParent && exists is Queue && parent is ExactParent && drift is CorruptParent
        && reserved is Reserved && settled is Ready && installing is Status && fenced == DispatchInProgress(7)
        && recovery == DispatchRecovery(8) && status is Status && zero is NoActiveTurn && active == ActiveTurn(9)
        && older is PreviousTurnConflict && new is Ready && missing is MissingConversation && blank is MissingConversation
        && generation is MissingGeneration && (target matches Target(id, 3) && id@ == " retained "@)
        && claimed is RecoverAttachment && stale is RecoverAttachment
        && direct is RuntimeUnavailable && failed is RuntimeUnavailable
        && message is Bind && funding is Checkpoint && metadata is MetadataUnsupported && task is MetadataUnsupported
        && ordinary is Ready && linear is Status && retry is RetryBind && refuse is ReturnError;
    assert(exact); // checks turn_execution_result with turn_client::check_turn_execution in fenced_timeout::turn::execution_retains_original_parent_turn_and_attachment
}

proof fn turn_completed_entry_has_one_answer<'entry, 'tag, T, F: Fn(&'tag T, &'tag T) -> bool>(
    agent: &'entry str, turn: Option<u64>, observed: &'tag T, completed: &'tag T, same_kind: F,
    one: Option<(&'entry str, u64)>, other: Option<(&'entry str, u64)>,
)
    requires
        turn_completed_entry_single_answer(observed, completed, same_kind),
        turn_completed_entry_result(agent, turn, observed, completed, same_kind, one),
        turn_completed_entry_result(agent, turn, observed, completed, same_kind, other),
    ensures
        one == other,
{
}

pub fn check_turn_completed_entry<'entry, 'tag, T, F: Fn(&'tag T, &'tag T) -> bool>(
    agent: &'entry str, turn: Option<u64>, observed: &'tag T, completed: &'tag T, same_kind: F,
)
    requires turn_completed_entry_single_answer(observed, completed, same_kind),
{
    let result = turn_completed_entry(agent, turn, observed, completed, same_kind);
    let kind = |observed: &u8, completed: &u8| -> (same: bool)
        ensures same == (*observed == *completed)
    { *observed == *completed };
    let exact = turn_completed_entry("agent", Some(0), &1u8, &1u8, kind);
    let lookalike = turn_completed_entry("agent", Some(0), &2u8, &1u8, kind);
    let missing = turn_completed_entry("agent", None, &1u8, &1u8, kind);
    let ghost valid = (match turn {
        Some(sequence) => (result == Some((agent, sequence)) <==> same_kind.ensures((observed, completed), true))
            && (result is None <==> same_kind.ensures((observed, completed), false)),
        None => result is None,
    }) && exact == Some(("agent", 0u64)) && lookalike is None && missing is None;
    assert(valid); // checks turn_completed_entry_result with turn_client::check_turn_completed_entry in fenced_timeout::turn::completed_entry_requires_the_actual_completion_variant
}

pub fn check_turn_continuation_validation(input: ContinuationValidation<'_>) {
    use ContinuationValidation::*;
    let valid = turn_continuation_validation(input);
    let fingerprint = &[b'a'; 64];
    let artifact = &[b' '];
    let control = &[0xc2u8, 0x85u8];
    let base = Header {
        parent: "p", response: "r", fingerprint, binding_generation: 1,
        source_generation: None, source_expiry: 1, artifact, proof_object: true,
    };
    let allowed = turn_continuation_validation(base);
    let malformed = turn_continuation_validation(Header {
        parent: "p", response: "r", fingerprint, binding_generation: 1,
        source_generation: None, source_expiry: 1, artifact: control, proof_object: true,
    });
    let equal = turn_continuation_validation(Encoded(Some(16_384)));
    let above = turn_continuation_validation(Encoded(Some(16_385)));
    let absent = turn_continuation_validation(Encoded(None));
    proof {
        reveal_strlit("p");
        reveal_strlit("r");
        assert(fingerprint@.len() == 64);
        assert(forall |i: int| 0 <= i < 64 ==> fingerprint@[i] == b'a');
        assert(forall |i: int| 0 <= i < 64 ==> #[trigger] retained_key_byte(fingerprint@[i]));
        assert(forall |i: int| 0 <= i < artifact@.len() ==> !#[trigger] artifact_control_at(artifact, i));
        assert(artifact_control_at(control, 0));
    }
    let ghost exact = match input {
        Header { parent, response, fingerprint, binding_generation, source_generation,
            source_expiry, artifact, proof_object } => valid <==> parent@.len() > 0 && response@.len() > 0
            && retained_key_shape(fingerprint) && binding_generation > 0 && source_generation != Some(0)
            && source_expiry > 0 && 0 < artifact@.len() <= 128 && proof_object
            && (forall |i: int| 0 <= i < artifact@.len() ==> !#[trigger] artifact_control_at(artifact, i)),
        Encoded(bytes) => valid <==> bytes is Some && bytes.unwrap() <= 16_384,
    };
    let ghost witnessed = exact && allowed && !malformed && equal && !above && !absent;
    assert(witnessed); // checks turn_continuation_validation_result with turn_client::check_turn_continuation_validation in fenced_timeout::turn::continuation_requires_exact_parent_fields_and_bounded_proof
}

pub fn check_turn_canonical_command(input: CanonicalInput<'_>) {
    use CanonicalInput::*;
    let result = turn_canonical_command(input);
    let limit: &[(usize, usize)] = &[(64usize, 512usize)];
    let overflow: &[(usize, usize)] = &[(64usize, 513usize)];
    let exact = turn_canonical_command(Metadata(limit));
    let too_long = turn_canonical_command(Metadata(overflow));
    let previous = turn_canonical_command(Order(CanonicalOrder::At(Some(0))));
    let retained = turn_canonical_command(Order(CanonicalOrder::At(Some(u64::MAX))));
    let latest = turn_canonical_command(Order(CanonicalOrder::Latest(u64::MAX)));
    let interrupted = turn_canonical_command(Order(CanonicalOrder::Interrupted(0)));
    let task = turn_canonical_command(Steer { task: true, external: true });
    let event = turn_canonical_command(Steer { task: false, external: true });
    proof {
        assert(forall |i: int| 0 <= i < limit@.len() ==> #[trigger] canonical_metadata_at(limit, i));
        assert(!canonical_metadata_at(overflow, 0));
    }
    let ghost correct = match input {
        Metadata(entries) => {
            let valid = entries@.len() <= 16
                && (forall |i: int| 0 <= i < entries@.len() ==> #[trigger] canonical_metadata_at(entries, i));
            (result == Ok(()) <==> valid)
                && (result == Err(CanonicalRefusal::Metadata) <==> !valid)
        }
        Order(order) => {
            let previous_invalid = order == CanonicalOrder::At(Some(0))
                || (order matches CanonicalOrder::Latest(sequence)
                    && (sequence == 0 || sequence > i64::MAX as u64));
            let interrupted_invalid = order matches CanonicalOrder::Interrupted(sequence)
                && (sequence == 0 || sequence > i64::MAX as u64);
            (result == Ok(()) <==> !previous_invalid && !interrupted_invalid)
                && (result == Err(CanonicalRefusal::PreviousTurn) <==> previous_invalid)
                && (result == Err(CanonicalRefusal::InterruptedTurn) <==> interrupted_invalid)
        }
        Steer { task, external } =>
            (result == Err(CanonicalRefusal::SteerTask) <==> task)
                && (result == Err(CanonicalRefusal::SteerEvent) <==> !task && external)
                && (result == Ok(()) <==> !task && !external),
    };
    let ghost witnessed = correct && exact == Ok(()) && too_long == Err(CanonicalRefusal::Metadata)
        && previous == Err(CanonicalRefusal::PreviousTurn) && retained == Ok(())
        && latest == Err(CanonicalRefusal::PreviousTurn)
        && interrupted == Err(CanonicalRefusal::InterruptedTurn)
        && task == Err(CanonicalRefusal::SteerTask) && event == Err(CanonicalRefusal::SteerEvent);
    assert(witnessed); // checks turn_canonical_command_result with turn_client::check_turn_canonical_command in fenced_timeout::turn::canonical_header_keeps_legacy_predecessors_and_exact_refusals
}

pub fn check_turn_answer_context(check: AnswerContextCheck<'_>) {
    use AnswerContextCheck::*;
    use AnswerContextStep::*;
    let step = turn_answer_context(check);
    let absent = turn_answer_context(Stored { answer: None, predecessor: Some(7) });
    let wrong_order = turn_answer_context(Stored { answer: Some("12"), predecessor: None });
    let parse = turn_answer_context(Stored { answer: Some("12"), predecessor: Some(7) });
    let failed = turn_answer_context(Decimal { stored: "invalid", decoded: None });
    let exact = turn_answer_context(Decimal { stored: "12", decoded: Some((12, "12")) });
    let padded = turn_answer_context(Decimal { stored: "012", decoded: Some((12, "12")) });
    proof { reveal_strlit("12"); reveal_strlit("012"); }
    let ghost relation = match check {
        Stored { answer, predecessor } =>
            (step is Absent <==> answer is None)
                && (step is Invalid <==> answer is Some && predecessor is None)
                && (step is Parse <==> answer is Some && predecessor is Some),
        Decimal { stored, decoded } =>
            (step is Validate <==> (decoded matches Some((sequence, canonical)) && stored@ == canonical@))
                && (step is Invalid <==> decoded is None || (decoded matches Some((sequence, canonical))
                    && stored@ != canonical@)),
    };
    let ghost witnessed = relation && absent is Absent && wrong_order is Invalid
        && parse == (Parse { turn: 7, value: "12" }) && failed is Invalid && exact == Validate(12) && padded is Invalid;
    assert(witnessed); // checks turn_answer_context_result with turn_client::check_turn_answer_context in fenced_timeout::turn::answer_context_retains_only_the_explicit_original_decimal
}

pub fn check_turn_claimed_ledger<T, E>(check: ClaimedLedger<T, E>) {
    use ClaimedLedger::*;
    let ghost before = check;
    let result = turn_claimed_ledger(check);
    let valid = turn_claimed_ledger::<u64, u8>(Validated { validation: Ok(()), value: 29 });
    let corrupt = turn_claimed_ledger::<u64, u8>(Validated { validation: Err(1), value: 29 });
    let absent = turn_claimed_ledger::<u64, u8>(Lease(None));
    let exact = turn_claimed_ledger::<u64, u8>(Lease(Some(7)));
    let held = turn_claimed_ledger::<u64, u8>(Held { validation: Ok(()), claim: 13, dispatched: false });
    let bound = turn_claimed_ledger::<u64, u8>(Held { validation: Ok(()), claim: 13, dispatched: true });
    let stale = turn_claimed_ledger::<u64, u8>(Held { validation: Err(2), claim: 13, dispatched: false });
    let edited = turn_claimed_ledger::<u64, u8>(Effective(Ok(17)));
    let invalid = turn_claimed_ledger::<u64, u8>(Effective(Err(3)));
    let ghost correct = match before {
        Validated { validation, value } => (result == Ok(value) <==> validation is Ok)
            && (result == Err(ClaimedLedgerRefusal::Corrupt) <==> validation is Err),
        Lease(claim) => (result is Ok <==> claim is Some)
            && (result == Err(ClaimedLedgerRefusal::Conflict) <==> claim is None),
        Held { validation, claim, dispatched } => (result == Ok(claim) <==> validation is Ok && !dispatched)
            && (result == Err(ClaimedLedgerRefusal::Conflict) <==> validation is Err || dispatched),
        Effective(value) => (result is Ok <==> value is Ok)
            && (result == Err(ClaimedLedgerRefusal::Conflict) <==> value is Err),
    };
    let ghost witness = correct && valid == Ok(29) && corrupt == Err(ClaimedLedgerRefusal::Corrupt)
        && absent == Err(ClaimedLedgerRefusal::Conflict) && exact == Ok(7) && held == Ok(13)
        && bound == Err(ClaimedLedgerRefusal::Conflict) && stale == Err(ClaimedLedgerRefusal::Conflict)
        && edited == Ok(17) && invalid == Err(ClaimedLedgerRefusal::Conflict);
    assert(witness); // checks turn_claimed_ledger_result with turn_client::check_turn_claimed_ledger in fenced_timeout::turn::claimed_ledger_returns_the_original_claim_and_effective_command
}

pub fn check_turn_deferred_write(input: DeferredWrite<'_, u8, u64>) {
    use DeferredAction::*;
    use DeferredWritePlan::{Append, ReadAttempt, ReadFailure, Record};
    let ghost original = input;
    let plan = turn_deferred_write(input);
    let codes = DeferredRefusals { revoked: 1, expired: 2, agent: 3, authority: 4 };
    let revoked = turn_deferred_write::<u8, u64>(DeferredWrite::Decision { action: Revoked, codes, now: "now" });
    let expired = turn_deferred_write::<u8, u64>(DeferredWrite::Decision { action: Expired, codes, now: "now" });
    let agent = turn_deferred_write::<u8, u64>(DeferredWrite::Decision { action: AgentUnavailable, codes, now: "now" });
    let source = turn_deferred_write::<u8, u64>(DeferredWrite::Decision { action: AuthorityUnavailable, codes, now: "now" });
    let delay = turn_deferred_write::<u8, u64>(DeferredWrite::Decision { action: Requeue(4), codes, now: "now" });
    let wait = turn_deferred_write::<u8, u64>(DeferredWrite::Decision { action: Wait(1), codes, now: "now" });
    let taken = turn_deferred_write::<u8, u64>(DeferredWrite::Taken(Some(7)));
    let missing = turn_deferred_write::<u8, u64>(DeferredWrite::Taken(None));
    let attempt = turn_deferred_write::<u8, u64>(DeferredWrite::Attempt {
        dispatch: 7, failure: Some(10), original_time: "failure", fingerprint: "stored", cursor: 9, delay: 4,
    });
    let malformed = turn_deferred_write::<u8, u64>(DeferredWrite::Attempt {
        dispatch: 7, failure: None, original_time: "failure", fingerprint: "stored", cursor: 9, delay: 4,
    });
    let overflow = turn_deferred_write::<u8, u64>(DeferredWrite::Attempt {
        dispatch: 7, failure: Some(u64::MAX), original_time: "failure", fingerprint: "stored", cursor: 9, delay: 1,
    });
    let ghost exact = match original {
        DeferredWrite::Attempt { dispatch, failure, original_time, fingerprint, cursor, delay } =>
            (plan matches Append { dispatch: original_dispatch, at, fingerprint: original_fingerprint, cursor: saved, retry_at }
                && original_dispatch == dispatch && at == original_time && original_fingerprint == fingerprint
                && saved == cursor && (failure matches Some(parsed) && retry_at as int == parsed as int + delay as int))
            || (plan is Corrupt && (failure is None || (failure matches Some(parsed) && parsed as int + delay as int > u64::MAX))),
        _ => !(plan is Append),
    };
    let ghost witness = exact && revoked == (Record { code: 1, at: "now" })
        && expired == (Record { code: 2, at: "now" }) && agent == (Record { code: 3, at: "now" })
        && source == (Record { code: 4, at: "now" }) && delay == ReadAttempt(4)
        && wait is Corrupt && taken == ReadFailure(7) && missing is Corrupt
        && attempt == (Append {dispatch: 7, at: "failure", fingerprint: "stored", cursor: 9, retry_at: 14})
        && malformed is Corrupt && overflow is Corrupt;
    assert(witness); // checks turn_deferred_write_result with turn_client::check_turn_deferred_write in fenced_timeout::turn::deferred_write_keeps_original_failure_clock_and_dispatch
}

pub fn check_turn_retained_credit<T, E>(read: RetainedCreditRead<T, E>) {
    use RetainedCreditRead::*;
    use RetainedCreditRefusal::*;
    let ghost original = read;
    let result = turn_retained_credit(read);
    let decoded = turn_retained_credit::<u8, u8>(Decode(Ok(7)));
    let malformed = turn_retained_credit::<u8, u8>(Decode(Err(11)));
    let bound = turn_retained_credit::<u8, u8>(RequireBinding(Ok(Some(13))));
    let missing = turn_retained_credit::<u8, u8>(RequireBinding(Ok(None)));
    let refusal = turn_retained_credit::<u8, u8>(RequireBinding(Err(17)));
    let exact = turn_retained_credit::<u8, u8>(Identity { matches: true, value: 19 });
    let drift = turn_retained_credit::<u8, u8>(Identity { matches: false, value: 19 });
    let ghost relation = match original {
        Decode(read) => (result is Ok <==> read is Ok)
            && (result == Err(Corrupt) <==> read is Err),
        RequireBinding(read) => (result is Ok <==> read matches Ok(Some(_)))
            && (result == Err(Corrupt) <==> read matches Ok(None))
            && (read matches Err(error) && result == Err(Binding(error)) || read is Ok),
        Identity { matches, value } =>
            (result == Ok(value) <==> matches) && (result == Err(Corrupt) <==> !matches),
    };
    let ghost witness = relation && decoded == Ok(7) && malformed == Err(Corrupt)
        && bound == Ok(13) && missing == Err(Corrupt) && refusal == Err(Binding(17))
        && exact == Ok(19) && drift == Err(Corrupt);
    assert(witness); // checks turn_retained_credit_result with turn_client::check_turn_retained_credit in fenced_timeout::turn::retained_credit_preserves_decoded_value_and_original_binding_refusal
}

pub fn check_turn_evidence_custody(input: EvidenceCustody<u64, u16>) {
    use EvidenceCustodyPlan::*;
    let ghost original = input;
    let plan = turn_evidence_custody(input);
    let prefix = turn_evidence_custody::<u64, u16>(EvidenceCustody::Prefix {
        original: 7, choice: VerificationStep::Start(3),
    });
    let invalid = turn_evidence_custody::<u64, u16>(EvidenceCustody::Prefix {
        original: 7, choice: VerificationStep::Invalid,
    });
    let valid = turn_evidence_custody::<u64, u16>(EvidenceCustody::Status {
        original: 13, choice: VerificationStep::Verified,
    });
    let corrupt = turn_evidence_custody::<u64, u16>(EvidenceCustody::Status {
        original: 13, choice: VerificationStep::Corrupt,
    });
    let qualified = turn_evidence_custody::<u64, u16>(EvidenceCustody::Qualified { source: 17, allowed: true });
    let rejected = turn_evidence_custody::<u64, u16>(EvidenceCustody::Qualified { source: 17, allowed: false });
    let missed = turn_evidence_custody::<u64, u16>(EvidenceCustody::End {
        source: 19, observed: Ok(FinishStatus::Completed), kind: InterruptObservation::MissedWrite,
    });
    let ended = turn_evidence_custody::<u64, u16>(EvidenceCustody::End {
        source: 23, observed: Ok(FinishStatus::InProgress), kind: InterruptObservation::EndedDispatch,
    });
    let different = turn_evidence_custody::<u64, u16>(EvidenceCustody::End {
        source: 23, observed: Ok(FinishStatus::Completed), kind: InterruptObservation::EndedDispatch,
    });
    let unavailable = turn_evidence_custody::<u64, u16>(EvidenceCustody::End {
        source: 23, observed: Err(33), kind: InterruptObservation::MissedWrite,
    });
    let ended_error = turn_evidence_custody::<u64, u16>(EvidenceCustody::End {
        source: 23, observed: Err(35), kind: InterruptObservation::EndedDispatch,
    });
    let remain = turn_evidence_custody::<u64, u16>(EvidenceCustody::Pending { fold: 29, choice: Ok(VerificationStep::Retain) });
    let apply = turn_evidence_custody::<u64, u16>(EvidenceCustody::Pending { fold: 29, choice: Ok(VerificationStep::Apply) });
    let error = turn_evidence_custody::<u64, u16>(EvidenceCustody::Pending { fold: 29, choice: Err(33) });
    let ghost relation = match original {
        EvidenceCustody::Prefix { original, choice } => match choice {
            VerificationStep::Start(cursor) => plan == (Prefix { original, cursor }),
            VerificationStep::Invalid => plan is Invalid,
            _ => plan is Corrupt,
        },
        EvidenceCustody::Status { original, choice } => (plan == Verified(original) <==> choice is Verified)
            && (plan is Corrupt <==> !(choice is Verified)),
        EvidenceCustody::Qualified { source, allowed } => (plan == Verified(source) <==> allowed)
            && (plan is None <==> !allowed),
        EvidenceCustody::End { source, observed, kind } => {
            let exact = (kind is MissedWrite && observed == Ok(FinishStatus::Completed))
                || (kind is EndedDispatch && observed == Ok(FinishStatus::InProgress));
            match observed {
                Ok(_) => (plan == Verified(source) <==> exact) && (plan is None <==> !exact),
                Err(original) => plan == Refused(original),
            }
        }
        EvidenceCustody::Pending { fold, choice } => match choice {
            Ok(VerificationStep::Retain) => plan is Retain,
            Ok(_) => plan == Apply(fold),
            Err(error) => plan == Refused(error),
        },
    };
    let ghost witness = relation && prefix == (Prefix { original: 7, cursor: 3 }) && invalid is Invalid
        && valid == Verified(13) && corrupt is Corrupt && qualified == Verified(17) && rejected is None
        && missed == Verified(19) && ended == Verified(23) && different is None
        && unavailable == Refused(33) && ended_error == Refused(35)
        && remain is Retain && apply == Apply(29) && error == Refused(33);
    assert(witness); // checks turn_evidence_custody_result with turn_client::check_turn_evidence_custody in fenced_timeout::turn::verified_evidence_keeps_the_original_fold_and_refusal
}

pub fn check_turn_pending_skill(rows: &[TurnSkillState]) {
    use TurnSkillState::*;
    let blocked = turn_pending_skill(rows);
    let clear_rows: &[TurnSkillState] = &[Installed, Failed];
    let pending_rows: &[TurnSkillState] = &[Pending];
    let later_rows: &[TurnSkillState] = &[Installed, Failed, Pending];
    let empty_rows: &[TurnSkillState] = &[];
    let clear = turn_pending_skill(clear_rows);
    let pending = turn_pending_skill(pending_rows);
    let later = turn_pending_skill(later_rows);
    let empty = turn_pending_skill(empty_rows);
    proof {
        assert(clear_rows@.len() == 2 && clear_rows@[0] is Installed && clear_rows@[1] is Failed);
        assert(empty_rows@.len() == 0);
        assert(pending_rows@.len() == 1 && turn_pending_skill_at(pending_rows, 0));
        assert(later_rows@.len() == 3 && turn_pending_skill_at(later_rows, 2));
        assert forall |i: int| 0 <= i < clear_rows@.len() implies !#[trigger] turn_pending_skill_at(clear_rows, i) by {
            assert(i == 0 || i == 1);
        }
    }
    let ghost exists_pending = exists |i: int| 0 <= i < rows@.len() && #[trigger] turn_pending_skill_at(rows, i);
    let ghost exact = (blocked <==> exists_pending) && !clear && pending && later && !empty;
    assert(exact); // checks turn_pending_skill_result with turn_client::check_turn_pending_skill in fenced_timeout::turn::only_an_actual_pending_skill_blocks_conversation
}

pub fn check_turn_canonical_content(check: ContentCheck<'_>) {
    use ContentAction::*;
    let action = turn_canonical_content(check);
    let state = ContentState { bytes: 7, meaningful: false, external: false };
    let start = turn_canonical_content(ContentCheck::Count(32));
    let excess = turn_canonical_content(ContentCheck::Count(33));
    let exact = turn_canonical_content(ContentCheck::Text {
        state, text_bytes: 3, meaningful: Some(true), follows_text: true, limit: 10,
    });
    let overflow = turn_canonical_content(ContentCheck::Text {
        state, text_bytes: usize::MAX, meaningful: None, follows_text: false, limit: usize::MAX,
    });
    let repeated = turn_canonical_content(ContentCheck::Event(ContentState { external: true, ..state }));
    let event = turn_canonical_content(ContentCheck::EventBytes { state, reference_bytes: 4 });
    let invalid_attachment = turn_canonical_content(ContentCheck::Attachment {
        state, id_ok: true, media_ok: true, has_slash: true, fingerprint: &[b'a'; 64], size: 0,
    });
    let empty = turn_canonical_content(ContentCheck::Finish { state, task: true, limit: 7 });
    let event_task = turn_canonical_content(ContentCheck::Finish {
        state: ContentState { meaningful: true, external: true, ..state }, task: true, limit: 7,
    });
    let ready = turn_canonical_content(ContentCheck::Finish {
        state: ContentState { meaningful: true, ..state }, task: true, limit: 7,
    });
    let ghost text_state = ContentState { bytes: 10, meaningful: true, external: false };
    let ghost event_state = ContentState { bytes: 11, meaningful: false, external: true };
    let ghost general = match check {
        ContentCheck::Count(count) =>
            (action is Read <==> 0 < count <= 32) && (action is InvalidCount <==> count == 0 || count > 32),
        ContentCheck::Text { state, text_bytes, meaningful, follows_text, limit } => {
            let bytes = state.bytes as int + text_bytes as int;
            (action is TooLarge <==> bytes > limit)
                && (action is ReadText <==> bytes <= limit && meaningful is None)
                && (action is Merge <==> bytes <= limit && meaningful is Some && follows_text)
                && (action is Append <==> bytes <= limit && meaningful is Some && !follows_text)
        }
        ContentCheck::Event(state) => (action is RepeatedEvent <==> state.external)
            && (action is Read <==> !state.external),
        ContentCheck::EventBytes { state, reference_bytes } =>
            (action is TooLarge <==> state.bytes as int + reference_bytes as int > usize::MAX)
                && (action is Append <==> state.bytes as int + reference_bytes as int <= usize::MAX),
        ContentCheck::Attachment { state, id_ok, media_ok, has_slash, fingerprint, size } => {
            let supported = id_ok && media_ok && has_slash && retained_key_shape(fingerprint) && size > 0;
            (action is Append <==> supported) && (action is InvalidAttachment <==> !supported)
        }
        ContentCheck::Finish { state, task, limit } =>
            (action is TooLarge <==> state.bytes > limit)
                && (action is Empty <==> state.bytes <= limit && !state.meaningful)
                && (action is EventTask <==> state.bytes <= limit && state.meaningful && state.external && task)
                && (action is ValidateTask <==> state.bytes <= limit && state.meaningful && (!state.external || !task)),
    };
    let ghost witness = general && start is Read && excess is InvalidCount && exact == Merge(text_state)
        && overflow is TooLarge && repeated is RepeatedEvent && event == Append(event_state)
        && invalid_attachment is InvalidAttachment && empty is Empty && event_task is EventTask && ready is ValidateTask;
    assert(witness); // checks turn_canonical_content_result with turn_client::check_turn_canonical_content in fenced_timeout::turn::canonical_content_keeps_original_bounds_and_adjacency
}

pub fn check_evidence_key_matches(expected: EvidenceKey<'_>, observed: Option<EvidenceKey<'_>>) {
    let equal = evidence_key_matches(expected, observed);
    let claim = TurnClaim { agent: "a", command: "c", holder: "h", fence: 2 };
    let held = EvidenceKey { claim, dispatch: None };
    let same = evidence_key_matches(held, Some(held));
    let missing = evidence_key_matches(held, None);
    let changed = evidence_key_matches(held, Some(EvidenceKey {
        claim: TurnClaim { fence: 3, ..claim }, ..held
    }));
    let ghost matches_key = observed matches Some(current)
        && current.claim.agent@ == expected.claim.agent@
        && current.claim.command@ == expected.claim.command@
        && current.claim.holder@ == expected.claim.holder@
        && current.claim.fence == expected.claim.fence
        && ((expected.dispatch is None && current.dispatch is None)
            || (expected.dispatch matches Some(left) && current.dispatch matches Some(right)
                && left.sequence == right.sequence && left.turn == right.turn
                && left.generation == right.generation && left.fenced_at@ == right.fenced_at@
                && left.delivery == right.delivery));
    let ghost exact = (equal <==> matches_key) && same && !missing && !changed;
    assert(exact); // checks evidence_key_matches_result with turn_client::check_evidence_key_matches in fenced_timeout::turn::dispatch_evidence_requires_the_original_lease_and_publication
}

pub fn check_retained_key_matches(key: &[u8]) {
    let valid = retained_key_matches(key);
    let missing = retained_key_matches(&[]);
    let ghost exact = (valid <==> key@.len() == 64
        && (forall |i: int| 0 <= i < key@.len() ==> #[trigger] retained_key_byte(key@[i])))
        && !missing;
    assert(exact); // checks retained_key_matches_result with turn_client::check_retained_key_matches in fenced_timeout::turn::retained_record_preserves_exact_header_and_source_lifetime
}
}
