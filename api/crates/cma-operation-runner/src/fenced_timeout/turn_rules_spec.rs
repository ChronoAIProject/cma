verus! {

pub open spec fn turn_claim_window_result(
    now: Option<u64>, lease_end: Option<u64>, deadline: Option<u64>, window: ClaimWindow,
) -> bool {
    let live = deadline is None || now is None || now.unwrap() < deadline.unwrap();
    let fits = lease_end is None || deadline is None || lease_end.unwrap() < deadline.unwrap();
    match window {
        ClaimWindow::Expired => !live,
        ClaimWindow::QueueDeadline => live && !fits,
        ClaimWindow::LeaseDeadline => live && fits,
    }
}

pub open spec fn turn_binding_result(
    binding: ControlBinding<'_>, control: ControlRecord<'_>, source: SourceRecord<'_>, valid: bool,
) -> bool {
    let control_key = control.command@ == binding.command@ && control.response is None;
    let owner = (source.owner matches TurnOwner::Person(a) && control.owner matches TurnOwner::Person(b) && a@ == b@)
        || (source.owner matches TurnOwner::Organization(a) && control.owner matches TurnOwner::Organization(b) && a@ == b@);
    let source_key = source.message && source.command@ == binding.response_command@
        && source.command@ != binding.command@ && source.command@.len() > 0
        && source.agent@ == control.agent@
        && (source.response matches Some(id) && id@ == binding.response@);
    let turn = Some(binding.turn);
    let turns = source.dispatched_turn == turn && control.target == turn
        && (control.dispatched_turn is None || control.dispatched_turn == turn);
    valid <==> control_key && source_key && turns && owner
}

pub open spec fn turn_send_result(
    dispatch: TurnDispatch<'_>, current: TurnSnapshot<'_>, allowed: bool,
) -> bool {
    let live = current.agent_live && current.parent_active && !current.capturing && !current.stop_requested;
    let address = current.agent@ == dispatch.agent@
        && (current.conversation matches Some(id) && id@ == dispatch.conversation@)
        && current.generation == Some(dispatch.generation) && current.turn == Some(dispatch.turn);
    let custody = current.operation matches Some(op) && op.dispatch_fenced
        && op.sequence == dispatch.operation && Some(op.turn) == current.turn
        && Some(op.generation) == current.generation;
    allowed <==> live && address && custody
}

pub open spec fn turn_bind_result(proposed: ProposedBind<'_>, step: BindDecision) -> bool {
    let op = proposed.operation;
    let next = proposed.last_sequence as int + 1;
    let fits = next <= u64::MAX;
    let successor = next == op.sequence;
    let same_generation = proposed.mutation_generation == op.generation;
    let fenced = op.dispatch_fenced && proposed.fenced_at@ == proposed.appended_at@
        && proposed.next_turn == Some(op.turn);
    let on_turn = proposed.target == proposed.next_turn && proposed.target == proposed.current_turn;
    let ready = successor && same_generation && fenced;
    match step {
        BindDecision::Corrupt => !fits,
        BindDecision::WrongGeneration => successor && !same_generation,
        BindDecision::WrongTurn => ready && !on_turn,
        BindDecision::Bind => ready && on_turn && !proposed.starts_turn,
        BindDecision::Conflict => fits && (!successor || (same_generation
            && (!fenced || (on_turn && proposed.starts_turn)))),
    }
}

pub open spec fn turn_settlement_result<C>(
    read: TurnReadback<'_>, attempt: TurnAttempt<C>, step: TurnSettlement<C>,
) -> bool {
    let exact = read.same_receipt && read.key@ == read.expected_key@ && read.turn == read.expected_turn;
    let unbound = exact && !read.terminal && read.dispatch is None;
    let timed = unbound && read.clock is Some;
    let (now, limit) = match read.clock {
        Some(c) => (c.now, c.deadline),
        None => (None, None),
    };
    let inline = timed && read.claim is None;
    let unchanged = inline && read.unchanged_record;
    let expired = now matches Some(at) && limit matches Some(end) && end <= at;
    let owned = timed && (read.claim matches Some(claim) && read.lease matches Some((held, _))
        && claim.agent@ == held.agent@ && claim.command@ == held.command@
        && claim.holder@ == held.holder@ && claim.fence == held.fence);
    let live = read.lease matches Some((_, Some(end))) && now matches Some(at) && at < end;
    let held = owned && live;
    let timed_out_interrupt = read.interrupt && expired && read.queued;
    let fresh = unchanged && !expired;
    let retry = attempt is Retry || attempt is RetryAttachment;
    match step {
        TurnSettlement::Corrupt => !exact || ((fresh || held) && attempt is Finished),
        TurnSettlement::Terminal => exact && read.terminal,
        TurnSettlement::Reconcile => exact && !read.terminal && read.dispatch is Some,
        TurnSettlement::ReadClock => unbound && read.clock is None,
        TurnSettlement::Superseded => inline && !unchanged,
        TurnSettlement::StaleClaim => timed && read.claim is Some && (!owned || (!live && !timed_out_interrupt)),
        TurnSettlement::Wait => fresh && retry,
        TurnSettlement::RejectUnclaimed(code) => fresh && (attempt matches TurnAttempt::Reject(c) && code == c),
        TurnSettlement::RejectClaimed(code) => held && (attempt matches TurnAttempt::Reject(c) && code == c),
        TurnSettlement::TimeoutUnclaimed => expired && (unchanged || (owned && !live && timed_out_interrupt)),
        TurnSettlement::TimeoutClaimed => held && expired && retry,
        TurnSettlement::Release => held && !expired && attempt is Retry,
        TurnSettlement::ReleaseForAttachment => held && !expired && attempt is RetryAttachment,
    }
}

pub open spec fn turn_renewal_result(
    retained: Option<u64>, requested: Option<u64>, revision: u64, step: Renewal,
) -> bool {
    let admissible = retained is None || (requested is Some && requested.unwrap() >= retained.unwrap());
    match step {
        Renewal::Invalid => !admissible,
        Renewal::Corrupt => admissible && revision == u64::MAX,
        Renewal::Extend(next) => admissible && next as int == revision as int + 1,
    }
}

pub open spec fn turn_selection_result(
    observed: Option<SelectedCommand<'_>>, selected: SelectedCommand<'_>, allow: bool,
) -> bool {
    allow <==> (observed is None || (observed matches Some(prior)
        && selected.revision == prior.revision && selected.id@ == prior.id@))
}

pub open spec fn turn_claim_receipt_result(
    expected: ExpectedClaim<'_>, observed: ClaimedTurn<'_>, same_receipt: bool,
    clock: Option<TurnClock>, step: ClaimReceipt,
) -> bool {
    let issued = same_receipt && !observed.dispatched
        && observed.agent@ == expected.agent@ && observed.holder@ == expected.holder@
        && observed.key@ == expected.key@ && observed.turn == expected.turn
        && observed.revision as int == expected.revision as int + 1;
    let expired = clock matches Some(time) && time.now matches Some(at) && time.deadline matches Some(end) && at >= end;
    let live = clock matches Some(time) && time.now matches Some(at) && observed.lease_until matches Some(end) && at < end;
    match step {
        ClaimReceipt::Corrupt => !issued,
        ClaimReceipt::ReadClock => issued && clock is None,
        ClaimReceipt::SettleTimeout => issued && expired,
        ClaimReceipt::Stale => issued && clock is Some && !expired && !live,
        ClaimReceipt::Drive => issued && clock is Some && !expired && live,
    }
}

pub open spec fn turn_inline_result(
    interrupt: bool, authority: bool, expires_at: &str, deadline: &str,
    observed: InlineObservation, step: InlineStep,
) -> bool {
    let eligible = interrupt && authority && expires_at@ == deadline@;
    match step {
        InlineStep::ClaimStored => !eligible || observed is NoLane || observed is PlanRefused,
        InlineStep::ReadLane => eligible && observed is NoLaneRead,
        InlineStep::Plan => eligible && observed is Lane,
        InlineStep::Predict => eligible && observed is Planned,
        InlineStep::Wait => eligible && observed is Busy,
        InlineStep::Execute => eligible && observed is Claimed,
    }
}

pub open spec fn turn_missed_result(read: MissedClaim, step: MissedStep) -> bool {
    let prior_stop = read.followup matches Some(t)
        && t.active_parent && t.ready_agent && t.blocking_interrupt;
    let proceed = read.unchanged && (!prior_stop || (read.recovery is Some && !read.recovery.unwrap()));
    let wait = proceed && read.ready_append is Some;
    let free = proceed && read.ready_append is None;
    let due = read.next_check matches Some(c)
        && c.now matches Some(next) && c.deadline matches Some(end) && end <= next;
    match step {
        MissedStep::Changed => !read.unchanged,
        MissedStep::ReadRecovery => read.unchanged && prior_stop && read.recovery is None,
        MissedStep::Retired => read.unchanged && prior_stop && (read.recovery is Some && read.recovery.unwrap()),
        MissedStep::PreviousOperation => wait && read.ready_append.unwrap().operation,
        MissedStep::TurnTimeout => wait && !read.ready_append.unwrap().operation
            && read.ready_append.unwrap().timeout,
        MissedStep::PreviousMessage => wait && !read.ready_append.unwrap().operation
            && !read.ready_append.unwrap().timeout && read.ready_append.unwrap().message,
        MissedStep::LaneUnclaimed => wait && !read.ready_append.unwrap().operation
            && !read.ready_append.unwrap().timeout && !read.ready_append.unwrap().message,
        MissedStep::ReadClock => free && read.interrupt && read.next_check is None,
        MissedStep::RecheckControl => free && read.interrupt && due,
        MissedStep::Prepare => free && (!read.interrupt || (read.next_check is Some && !due)),
    }
}

pub open spec fn turn_memory_scan_result(
    held: bool, startup: bool, holds_messages: bool, message: bool, ready: Option<bool>, step: MemoryScan,
) -> bool {
    let available = !startup && (!message || (!held && !holds_messages));
    match step {
        MemoryScan::Hold => !available,
        MemoryScan::Readiness => available && ready is None,
        MemoryScan::Select => available && ready is Some && ready.unwrap(),
        MemoryScan::Skip => available && ready is Some && !ready.unwrap() && !held && !holds_messages,
        MemoryScan::SkipWithHold => available && ready is Some && !ready.unwrap() && (held || holds_messages),
    }
}

pub open spec fn turn_approval_at(
    pending: Seq<Option<&str>>, requested: &str, i: int,
) -> bool {
    0 <= i < pending.len() && (pending[i] matches Some(id) && id@ == requested@)
}

pub open spec fn first_approval(
    pending: Seq<Option<&str>>, requested: &str, i: int,
) -> bool {
    turn_approval_at(pending, requested, i)
        && forall |j: int| 0 <= j < i ==> !#[trigger] turn_approval_at(pending, requested, j)
}

pub open spec fn turn_answer_result(
    pending: &[Option<&str>], requested: &str, step: ApprovalAnswer,
) -> bool {
    match step {
        ApprovalAnswer::Missing => forall |i: int| 0 <= i < pending.len()
            ==> !#[trigger] turn_approval_at(pending@, requested, i),
        ApprovalAnswer::KeepWaiting(i) => pending.len() > 1 && first_approval(pending@, requested, i as int),
        ApprovalAnswer::Resume(i) => pending.len() == 1 && first_approval(pending@, requested, i as int),
    }
}

pub open spec fn turn_approval_rollback_result(
    answer: bool, working: bool, waiting: bool, active: Option<u64>, turn: u64, step: ApprovalRollback,
) -> bool {
    let restore = active == Some(turn) && working;
    let request = active == Some(turn) && answer && (working || waiting);
    match step {
        ApprovalRollback::None => !restore && !request,
        ApprovalRollback::RestoreStatus => restore && !request,
        ApprovalRollback::RestoreRequest => request && !restore,
        ApprovalRollback::RestoreRequestAndStatus => request && restore,
    }
}

pub open spec fn turn_renew_step_result(
    remaining: u128, maximum: u128, reply: Option<RenewReply>, step: RenewStep,
) -> bool {
    match step {
        RenewStep::Attempt(n) => reply is None && remaining > 0 && n <= remaining && n <= maximum
            && (n == remaining || n == maximum),
        RenewStep::Stop => reply is None && remaining == 0,
        RenewStep::ReadConfirmation => reply == Some(RenewReply::Confirmed),
        RenewStep::ReadFailureTime => reply == Some(RenewReply::TimedOut)
            || reply == Some(RenewReply::Unavailable),
        RenewStep::ClaimLost => reply == Some(RenewReply::Refused),
    }
}

pub open spec fn turn_renew_retry_result(
    remaining: u128, interval: u128, previous: u32, step: RenewRetry,
) -> bool {
    let count = if previous < u32::MAX { previous as int + 1 } else { u32::MAX as int };
    match step {
        RenewRetry::Stop(failures) => remaining == 0 && failures as int == count,
        RenewRetry::Wait { failures, nanos } => remaining > 0 && failures as int == count
            && nanos <= interval && nanos <= remaining && (nanos == remaining || nanos == interval),
    }
}


pub open spec fn turn_issued_result(
    requested: &str, observed: &str, stopping: bool, target: Option<u64>, active: Option<u64>,
    use_issued: bool,
) -> bool {
    use_issued <==> !stopping && requested@ == observed@ && active is Some && active == target
}

pub open spec fn turn_bind_retry_result(
    conflict: bool, admitted: bool, clock: Option<TurnClock>, step: BindRetry,
) -> bool {
    let expired = clock matches Some(sample) && sample.now matches Some(now)
        && sample.deadline matches Some(limit) && limit <= now;
    match step {
        BindRetry::ReturnError => !conflict || (admitted && expired),
        BindRetry::ReadClock => conflict && admitted && clock is None,
        BindRetry::Refresh => conflict && (!admitted || (clock is Some && !expired)),
    }
}

pub open spec fn turn_readiness_result(probe: ReadinessProbe, allowed: bool) -> bool {
    match probe {
        ReadinessProbe::Interrupt { interrupt } => allowed == interrupt,
        ReadinessProbe::Envelope { continuation, guarded } => !allowed <==> guarded || continuation,
        ReadinessProbe::Target { interactive, interrupt } => !allowed <==> !interactive && !interrupt,
        ReadinessProbe::Pin { target, unique } => !allowed <==> !target || !unique,
        ReadinessProbe::Append { ordinary, startup } => !allowed <==> startup || !ordinary,
        ReadinessProbe::ReadyAppend { ready, active } => !allowed <==> !active || !ready,
    }
}

pub open spec fn turn_input_result(
    observed: InputObservation, step: InputStep,
) -> bool {
    let deferred = observed matches InputObservation::Failure { continuation, unavailable }
        && continuation && unavailable;
    let checked = observed matches InputObservation::Snapshot(Some(valid)) && valid;
    let granted = observed matches InputObservation::Fence(current) && current;
    match step {
        InputStep::Refuse => !deferred && !checked && !granted,
        InputStep::Unavailable => deferred,
        InputStep::CheckFence => checked,
        InputStep::Send => granted,
    }
}

pub open spec fn turn_bind_gate_result(gate: BindGate<'_>, step: BindGateStep) -> bool {
    match gate {
        BindGate::Claim { needs_execution, execution, claimed } => {
            let permitted = execution || !needs_execution;
            match step {
                BindGateStep::Authorization => !permitted,
                BindGateStep::Invalid => permitted && !claimed,
                _ => step is ValidateClaim && permitted && claimed,
            }
        }
        BindGate::Lane { same_lease, order, last_order, execution, trigger } => {
            let held = same_lease && order <= last_order;
            match step {
                BindGateStep::Corrupt => !held,
                BindGateStep::Execution => held && execution,
                BindGateStep::Trigger => held && !execution && trigger,
                _ => step is Personal && held && !execution && !trigger,
            }
        }
        BindGate::Personal { first, channel_actor, channel_source, owner, subject } => {
            let ordinary = !first && !channel_actor && !channel_source
                && (owner matches TurnOwner::Person(person) && person@ == subject@);
            (step is Personal && ordinary) || (step is Conflict && !ordinary)
        }
        BindGate::Queue {
            guarded, before_restart, restarting, queued, dispatched, expired,
            agent, proposed, command, stopping, blocked,
        } => {
            let waiting = guarded && queued && !dispatched && !before_restart && !restarting;
            let target = agent@ == proposed@ && agent@ == command@ && !stopping && !blocked;
            match step {
                BindGateStep::Expired => waiting && expired,
                BindGateStep::InspectOperation => waiting && !expired && target,
                _ => step is Conflict && (!waiting || (!expired && !target)),
            }
        }
    }
}

pub open spec fn turn_bind_write_result(evidence: BindEvidence<'_>, step: BindWrite) -> bool {
    match evidence {
        BindEvidence::Header {
            last, generation, operation, fenced_at, appended_at, active, first_log,
        } => {
            let successor = operation.sequence as int == last as int + 1;
            let same = operation.generation == generation;
            let logged = operation.dispatch_fenced && fenced_at@ == appended_at@
                && active == Some(operation.turn) && first_log;
            match step {
                BindWrite::Corrupt => last == u64::MAX,
                BindWrite::WrongGeneration => successor && !same,
                BindWrite::CheckTask => successor && same && logged,
                _ => step is Conflict && last < u64::MAX && (!successor || (same && !logged)),
            }
        }
        BindEvidence::Task { matches } => {
            (step is CheckTarget && matches) || (step is Conflict && !matches)
        }
        BindEvidence::Payload { intent, text, metadata, revision } => {
            let exact = metadata && text && intent;
            match step {
                BindWrite::Write(next) => exact && next as int == revision as int + 1,
                BindWrite::Corrupt => exact && revision == u64::MAX,
                _ => step is Conflict && !exact,
            }
        }
    }
}

pub open spec fn turn_drive_result<A>(observed: DriveObservation<A>, step: DriveStep<A>) -> bool {
    match step {
        DriveStep::Abort => observed matches DriveObservation::Start { remaining } && remaining == 0,
        DriveStep::Execute => observed matches DriveObservation::Start { remaining } && remaining > 0,
        DriveStep::Retry => observed matches DriveObservation::Poll { renewal_ended, attempt }
            && (renewal_ended || attempt is TimedOut || attempt is Unobserved),
        DriveStep::Settle(value) => observed matches DriveObservation::Poll { renewal_ended, attempt }
            && !renewal_ended && attempt == DriveAttempt::Completed(value),
    }
}

pub open spec fn turn_bind_input_result(input: BindInput, step: BindInputStep) -> bool {
    match input {
        BindInput::Message {
            ready, has_turn, undelivered, first_permits, targeted, sequence, turn,
            after, latest, second_log, metadata,
        } => {
            let idle = ready && !has_turn && !undelivered;
            let vacant = idle && (first_permits matches Some(allowed) && allowed) && !targeted;
            let next = turn as int == sequence as int + 1 && (after is None || after == latest);
            let starts = next && (second_log matches Some(exact) && exact);
            match step {
                BindInputStep::CheckFirst => idle && first_permits is None,
                BindInputStep::CheckSecond => vacant && next && second_log is None,
                BindInputStep::Corrupt => vacant && sequence == u64::MAX,
                BindInputStep::Message => vacant && starts && !metadata,
                BindInputStep::MessageWithMetadata => vacant && starts && metadata,
                _ => step is Conflict && (!idle
                    || (first_permits is Some && (!vacant || (sequence < u64::MAX
                        && (!next || (second_log matches Some(exact) && !exact)))))),
            }
        }
        BindInput::Answer { resolved } => (step is Answer && resolved) || (step is Conflict && !resolved),
        BindInput::Text { converted } => (step is Text && converted) || (step is NotAdmissible && !converted),
    }
}

pub open spec fn turn_memory_work_result(work: MemoryWork, step: MemoryWorkStep) -> bool {
    match work {
        MemoryWork::Lane { live } => (step is Scan && (live matches Some(held) && !held))
            || (step is Skip && (live is None || (live matches Some(held) && held))),
        MemoryWork::Mutation { same_lease } => (step is Update && same_lease)
            || (step is Corrupt && !same_lease),
        MemoryWork::Release { revision } => (step matches MemoryWorkStep::Release(next)
            && next as int == revision as int + 1) || (step is Corrupt && revision == u64::MAX),
        MemoryWork::Refuse { startup } => (step is Stale && startup) || (step is Refuse && !startup),
        MemoryWork::Readback { dispatched, terminal } => (step is Fold && dispatched && !terminal)
            || (step is Return && (terminal || !dispatched)),
        MemoryWork::RetryAuthority { deferred } => (step is VerifyRetry && deferred)
            || (step is Apply && !deferred),
        MemoryWork::Evidence { changed } => (step is Publish && changed) || (step is Return && !changed),
    }
}

pub open spec fn turn_refusal_result(facts: RefusalFacts, step: RefusalStep) -> bool {
    match facts {
        RefusalFacts::Claimed { queued, dispatched } =>
            (step is Conflict && (dispatched || !queued)) || (step is Record && queued && !dispatched),
        RefusalFacts::Unclaimed {
            valid_clock, expected, revision, queued, dispatched, live,
        } => {
            let waiting = queued && expected == revision && !live && !dispatched;
            match step {
                RefusalStep::Invalid => !valid_clock,
                RefusalStep::Stale => valid_clock && !waiting,
                _ => step is Record && valid_clock && waiting,
            }
        }
        RefusalFacts::Record { timeout, expired, revision, precise, legacy_differs } => {
            let allowed = !timeout || expired;
            (step is Invalid && !allowed) || (step is Corrupt && allowed && revision == u64::MAX)
                || (step matches RefusalStep::Write { revision: next, precise: keep, warn }
                    && allowed && next as int == revision as int + 1 && keep == precise && warn == legacy_differs)
        }
    }
}

pub open spec fn turn_evidence_result(facts: FoldEvidence<'_>, step: FoldStep) -> bool {
    match facts {
        FoldEvidence::Snapshot {
            agent, claimed_agent, last, cursor, fence_seen, turn_seen, same_dispatch, previous,
            closed_approval, live, generation, dispatched_generation, terminal, message, active, turn,
        } => {
            let complete = agent@ == claimed_agent@ && last == cursor && fence_seen && turn_seen
                && same_dispatch && (previous is None || previous.unwrap() <= cursor);
            let current = live && generation == Some(dispatched_generation);
            let valid = complete && !(closed_approval && current);
            let pending = valid && current && !terminal && message;
            match step {
                FoldStep::Corrupt => !valid || (pending && active != Some(turn)),
                FoldStep::RuntimeLost => valid && !current && !terminal,
                FoldStep::CheckApproval => pending && active == Some(turn),
                _ => step is Continue && valid && (terminal || (current && !message)),
            }
        }
        FoldEvidence::Approval {
            bound, command, dispatched_command, operation, dispatched_operation, waiting,
        } => {
            let exact = waiting && bound && command@ == dispatched_command@ && operation == dispatched_operation;
            (step is Waiting && exact) || (step is Continue && !exact)
        }
        FoldEvidence::Release { terminal, delivered, same_claim } => {
            let done = terminal || delivered;
            (step is Retain && !done) || (step is ClearBoth && done && same_claim)
                || (step is ClearCommand && done && !same_claim)
        }
        FoldEvidence::Publish { unchanged, revision } => (step is Unchanged && unchanged)
            || (step is Corrupt && !unchanged && revision == u64::MAX)
            || (step matches FoldStep::Write(next) && !unchanged && next as int == revision as int + 1),
    }
}

pub open spec fn turn_delivery_result(
    previous: LedgerDelivery, next: LedgerDelivery, message: bool, trigger: bool,
    terminal: bool, pending: bool, step: DeliveryStep,
) -> bool {
    let received = next is WriteConfirmed || next is ExecutionObserved;
    let failed = next is PreWriteFailed || next is RuntimeLost;
    let allowed = previous == next || previous is DispatchFenced
        || (previous is RecoveryRequired && (received || failed))
        || (previous is WriteConfirmed && next is ExecutionObserved);
    let resume = message && trigger && !terminal && !pending;
    match step {
        DeliveryStep::Corrupt => !allowed,
        DeliveryStep::Complete => allowed && received && !message,
        DeliveryStep::Wait => allowed && next is RecoveryRequired && trigger && !terminal,
        DeliveryStep::Resume => allowed && received && resume,
        DeliveryStep::PreWriteFailure => allowed && next is PreWriteFailed,
        DeliveryStep::RuntimeLost => allowed && next is RuntimeLost,
        DeliveryStep::Keep => allowed && (next is DispatchFenced
            || (next is RecoveryRequired && (!trigger || terminal))
            || (received && message && !resume)),
    }
}

pub open spec fn turn_finish_result(
    previous: FinishStatus, next: FinishStatus, retained: Option<FinishFailure>,
    incoming: Option<FinishFailure>, step: FinishStep,
) -> bool {
    let terminal = previous is Completed || previous is Failed || previous is Cancelled;
    let original = previous is Failed && next is Cancelled && retained == Some(FinishFailure::RuntimeLost);
    let lost = previous is Cancelled && next is Failed && incoming == Some(FinishFailure::RuntimeLost);
    let accepted = !original && (!terminal || previous == next || lost);
    match step {
        FinishStep::Keep => original,
        FinishStep::Corrupt => !original && !accepted,
        FinishStep::RetainFailure => accepted && retained is Some,
        FinishStep::Apply => accepted && retained is None,
    }
}

pub open spec fn turn_lease_result(
    lane: Option<TurnLease<'_>>, command: Option<TurnLease<'_>>, equal: bool,
) -> bool {
    let absent = lane is None && command is None;
    let identity = lane matches Some(left) && command matches Some(right)
        && left.claim.agent@ == right.claim.agent@ && left.claim.command@ == right.claim.command@
        && left.claim.holder@ == right.claim.holder@ && left.claim.fence == right.claim.fence;
    let exact = absent || (identity && lane.unwrap().expires_at@ == command.unwrap().expires_at@);
    (exact ==> equal) && (equal ==> exact)
}

pub open spec fn turn_log_result(log: BindLog<'_>, equal: bool) -> bool {
    match log {
        BindLog::Fence { sequence, expected, kind, expected_kind, fenced } =>
            equal <==> fenced && expected == sequence && expected_kind@ == kind@,
        BindLog::Start { turn, expected, model, expected_model, origin, expected_origin } =>
            equal <==> expected == turn
                && (model matches Some(value) && value@ == expected_model@)
                && (origin matches Some(value) && value@ == expected_origin@),
        BindLog::Answer { approval, expected, decision, expected_decision } =>
            equal <==> expected@ == approval@ && expected_decision@ == decision@,
    }
}

pub open spec fn turn_metadata_at(left: MetadataFields<'_>, right: MetadataFields<'_>, i: int) -> bool {
    left.items@[i].0@ == right.items@[i].0@ && left.items@[i].1@ == right.items@[i].1@
}

pub open spec fn turn_optional_text(left: Option<&str>, right: Option<&str>) -> bool {
    (left is None && right is None)
        || (left matches Some(a) && right matches Some(b) && a@ == b@)
}

pub open spec fn turn_payload_result(payload: BindPayload<'_>, equal: bool) -> bool {
    match payload {
        BindPayload::Intent { expected, observed } => {
            let same = expected.kind@ == observed.kind@ && turn_optional_text(expected.value, observed.value);
            let exact = same && turn_optional_text(expected.decision, observed.decision);
            (exact ==> equal) && (equal ==> exact)
        }
        BindPayload::Text { expected, observed } =>
            equal <==> (expected is None && observed@.len() == 0)
                || (expected matches Some(text) && observed@.len() == 1 && observed@[0]@ == text@),
        BindPayload::Metadata { expected, observed } =>
            equal <==> (expected is None && observed@.len() == 0)
                || (expected matches Some(wanted) && observed@.len() == 1
                    && wanted.turn == observed@[0].turn && wanted.items@.len() == observed@[0].items@.len()
                    && (forall |i: int| 0 <= i < wanted.items@.len() ==>
                        #[trigger] turn_metadata_at(wanted, observed@[0], i))),
    }
}

pub open spec fn turn_evidence_key_result(
    expected: EvidenceKey<'_>, observed: Option<EvidenceKey<'_>>, equal: bool,
) -> bool {
    equal <==> exact_evidence_key(expected, observed)
}

pub open spec fn evidence_key_matches_result(
    expected: EvidenceKey<'_>, observed: Option<EvidenceKey<'_>>, equal: bool,
) -> bool {
    equal <==> exact_evidence_key(expected, observed)
}

pub open spec fn exact_evidence_key(
    expected: EvidenceKey<'_>, observed: Option<EvidenceKey<'_>>,
) -> bool {
    let retained = observed matches Some(current)
        && current.claim.agent@ == expected.claim.agent@ && current.claim.command@ == expected.claim.command@
        && current.claim.holder@ == expected.claim.holder@ && current.claim.fence == expected.claim.fence;
    let publication = observed matches Some(current)
        && ((expected.dispatch is None && current.dispatch is None)
            || (expected.dispatch matches Some(left) && current.dispatch matches Some(right)
                && left.sequence == right.sequence && left.turn == right.turn
                && left.generation == right.generation && left.fenced_at@ == right.fenced_at@
                && left.delivery == right.delivery));
    retained && publication
}

pub open spec fn turn_log_observation_result(event: LogObservation<'_>, step: LogStep) -> bool {
    match event {
        LogObservation::Entry { sealed, agent, expected, cursor, sequence, valid_clock } => {
            let valid = !sealed && valid_clock && agent@ == expected@ && sequence as int == cursor as int + 1;
            (step is Advance && valid) || (step is Corrupt && !valid)
        }
        LogObservation::Start { sequence, turn, expected, message, origin, expected_origin } => {
            let identified = !message || (origin matches Some(id) && id@ == expected_origin@);
            (step is Start && turn == sequence && turn != expected)
                || (step is StartExpected && turn == sequence && turn == expected && identified)
                || (step is Corrupt && turn != sequence)
                || (step is BadOrigin && turn == sequence && turn == expected && !identified)
        }
        LogObservation::Fence { sequence, expected, at, fenced_at, exact_log, message, active, turn } => {
            let matches_fence = exact_log && at@ == fenced_at@ && (message || active == Some(turn));
            (step is Ignore && sequence != expected)
                || (step is Corrupt && sequence == expected && !matches_fence)
                || (step is Fence && sequence == expected && matches_fence)
        }
        LogObservation::Delivery { sequence, expected, kind, expected_kind, state } => {
            let ours = sequence == expected && kind@ == expected_kind@;
            (step is Ignore && sequence != expected)
                || (step is Corrupt && sequence == expected && kind@ != expected_kind@)
                || (step is KeepAmbiguity && ours && state is RecoveryRequired)
                || (step is PreWrite && ours && state is PreWriteFailed)
                || (step is ApplyDelivery && ours && !(state is RecoveryRequired) && !(state is PreWriteFailed))
        }
        LogObservation::End {
            turn, expected, active, message, interrupt, interrupted, failed, delivery,
        } => {
            let ours = turn == expected;
            let missed = interrupt && !interrupted && active == Some(turn)
                && (delivery is WriteConfirmed || delivery is DispatchFenced || delivery is RecoveryRequired);
            (step is Ignore && (!ours || (!message && !missed)))
                || (step is Missed && ours && !message && missed)
                || (step is Cancel && ours && message && interrupted)
                || (step is Fail && ours && message && !interrupted && failed)
                || (step is Complete && ours && message && !interrupted && !failed)
        }
        LogObservation::Approval { message, terminal, active, turn } => {
            let applies = message && active == Some(turn) && !terminal;
            (step is Approval && applies) || (step is Ignore && !applies)
        }
        LogObservation::Deferred { source, prewrite, prior, sequence, at, expected, detail } => {
            let adjacent = prior matches Some((last, stamp)) && last as int + 1 == sequence as int
                && stamp@ == at@;
            let deferred = source && prewrite && adjacent && (expected matches Some(value) && value@ == detail@);
            (step is Deferred && deferred) || (step is Ignore && !deferred)
        }
    }
}

pub open spec fn turn_resolution_result<C>(
    observed: ResolutionObservation<C>, step: ResolutionStep<C>,
) -> bool {
    match observed {
        ResolutionObservation::Approval { remaining } =>
            (step is Resume && remaining == 0) || (step is Keep && remaining > 0),
        ResolutionObservation::Failure { retained, fallback } =>
            step matches ResolutionStep::Record(code)
                && ((retained is None && code == fallback) || retained == Some(code)),
    }
}

pub open spec fn turn_attachment_result(
    waiting: bool, append: bool, delay: Option<u128>, floor: u128, step: AttachmentStep,
) -> bool {
    match step {
        AttachmentStep::Immediate => !waiting,
        AttachmentStep::Control => waiting && !append,
        AttachmentStep::ReadDelay => waiting && append && delay is None,
        AttachmentStep::Append(nanos) => waiting && append && (delay matches Some(initial)
            && nanos >= initial && nanos >= floor && (nanos == initial || nanos == floor)),
    }
}

pub open spec fn turn_held_result(
    record: HeldCommand<'_>, claim: TurnClaim<'_>, now: Option<u64>, allowed: bool,
) -> bool {
    let attached = record.agent@ == claim.agent@ && record.command@ == claim.command@ && !record.terminal;
    let holder = record.lease matches Some((held, Some(end))) && now matches Some(at)
        && held.agent@ == claim.agent@ && held.command@ == claim.command@
        && held.holder@ == claim.holder@ && held.fence == claim.fence && at < end;
    allowed <==> attached && holder
}

pub open spec fn turn_pacing_result(input: PacingInput, step: PacingStep) -> bool {
    match input {
        PacingInput::Append { interactive_source, ordinary_actor, message, now, deadline, admitted } => {
            let eligible = interactive_source && ordinary_actor && message
                && (now matches Some(at) && deadline matches Some(limit) && admitted matches Some(start)
                    && start <= at && at < limit);
            let age = now.unwrap() as int - admitted.unwrap() as int;
            (step is Normal && (!eligible || age >= 120))
                || (step is OneSecond && eligible && age < 30)
                || (step is FiveSeconds && eligible && 30 <= age && age < 120)
        }
        PacingInput::Cooldown { interrupt, requested, remaining, control } =>
            (step is Requested && requested < remaining)
                || (step is Control && requested >= remaining && interrupt && control < remaining)
                || (step is Remaining && requested >= remaining && (!interrupt || control >= remaining)),
    }
}

pub open spec fn turn_authority_result(check: AuthorityCheck<'_>, step: AuthorityStep) -> bool {
    match check {
        AuthorityCheck::Window { remaining, credit } => (step is Revalidate && remaining == 0)
            || (step is Resource && remaining > 0 && !credit)
            || (step is Credit && remaining > 0 && credit),
        AuthorityCheck::Source { continuation, guard } => (step is CheckSource && guard)
            || (step is NotFound && !guard && continuation)
            || (step is ReadSnapshot && !guard && !continuation),
        AuthorityCheck::Revoked => step is NotFound,
        AuthorityCheck::Unavailable | AuthorityCheck::RenewalRequired | AuthorityCheck::GuardTimeout =>
            step is Unavailable,
        AuthorityCheck::SnapshotTimeout => step is Revalidate,
        AuthorityCheck::Policy { original, current } => {
            let same = original.sandbox@ == current.sandbox@ && original.created_at@ == current.created_at@
                && original.revision == current.revision;
            (step is ReadScope && same) || (step is Conflict && !same)
        }
        AuthorityCheck::Scope { exact } =>
            (step is CheckLineage && exact) || (step is Conflict && !exact),
        AuthorityCheck::Lineage { exact, credit } => (step is Credit && exact && credit)
            || (step is Accept && exact && !credit) || (step is Conflict && !exact),
    }
}

pub open spec fn turn_scope_result(original: TurnScope<'_>, observed: TurnScope<'_>, equal: bool) -> bool {
    let owner = (original.owner matches TurnOwner::Person(left) && observed.owner matches TurnOwner::Person(right)
        && left@ == right@) || (original.owner matches TurnOwner::Organization(left)
        && observed.owner matches TurnOwner::Organization(right) && left@ == right@);
    equal <==> owner && original.sandbox@ == observed.sandbox@ && turn_optional_text(original.agent, observed.agent)
        && original.isolated == observed.isolated
}

pub open spec fn turn_lineage_result(
    original: Option<TurnLineage<'_>>, observed: Option<TurnLineage<'_>>, profile_matches: bool, equal: bool,
) -> bool {
    equal <==> (original matches Some(left) && observed matches Some(right)
        && left.agent@ == right.agent@ && left.created@ == right.created@ && left.owner@ == right.owner@
        && left.sandbox@ == right.sandbox@ && left.workspace@ == right.workspace@ && left.worktree@ == right.worktree@
        && profile_matches && left.agent_revision <= right.agent_revision
        && left.workspace_id@ == right.workspace_id@ && left.workspace_created@ == right.workspace_created@
        && left.workspace_revision <= right.workspace_revision
        && left.worktree_id@ == right.worktree_id@ && left.path@ == right.path@
        && left.branch@ == right.branch@ && left.base@ == right.base@ && turn_optional_text(left.assigned, right.assigned)
        && left.worktree_revision <= right.worktree_revision)
}

pub open spec fn turn_preparation_result<C>(
    check: PreparationCheck<C>, step: PreparationStep<C>,
) -> bool {
    match check {
        PreparationCheck::Row { queued, dispatched, lease_until, now, deadline } => {
            let available = queued && !dispatched
                && !(now matches Some(at) && lease_until matches Some(end) && at < end)
                && !(now matches Some(at) && deadline matches Some(limit) && at >= limit);
            (step is CheckAuthority && available) || (step is Stop && !available)
        }
        PreparationCheck::Authority { supplied, exact_revival } =>
            (step is PrepareQueued && !supplied)
                || (step is PrepareRevival && supplied && exact_revival)
                || (step is Corrupt && supplied && !exact_revival),
        PreparationCheck::Outcome { rejection } =>
            (step is Recheck && rejection is None)
                || (step matches PreparationStep::Reject(code) && rejection == Some(code)),
        PreparationCheck::Delay { channel_actor, channel_source, priority } => {
            let fast = priority == 0 || (channel_actor && channel_source);
            (step is Fast && fast) || (step is ReadAge && !fast)
        }
    }
}

pub open spec fn turn_claim_access_result(check: ClaimAccess<'_>, step: ClaimAccessStep) -> bool {
    match check {
        ClaimAccess::Source { allowed } => (step is ValidateLedger && allowed) || (step is Forbidden && !allowed),
        ClaimAccess::Ledger { valid } => (step is CheckAuthority && valid) || (step is Corrupt && !valid),
        ClaimAccess::Envelope { allowed } => (step is ReadLease && allowed) || (step is Forbidden && !allowed),
        ClaimAccess::Personal { caller, owner, direct_subject, continuation } => {
            let personal = !continuation && (owner matches TurnOwner::Person(subject) && subject@ == caller@)
                && (direct_subject matches Some(actor) && actor@ == caller@);
            (step is ReadLease && personal) || (step is Forbidden && !personal)
        }
        ClaimAccess::Lease { present } => (step is CheckLease && present) || (step is Conflict && !present),
        ClaimAccess::Held { valid, dispatched } =>
            (step is Fund && valid && !dispatched) || (step is Conflict && (!valid || dispatched)),
        ClaimAccess::Effective { valid } => (step is Execute && valid) || (step is Conflict && !valid),
    }
}

pub open spec fn turn_interrupt_gate_result(check: InterruptCheck, step: InterruptStep) -> bool {
    match check {
        InterruptCheck::Status { mode, turn } => {
            let active = turn matches Some(sequence) && sequence > 0;
            (step is StatusConflict && mode is Other)
                || (step is NoActiveTurn && !(mode is Other) && !active)
                || (step is RequestProof && !(mode is Other) && active)
        }
        InterruptCheck::First { delivery } => {
            let blocked = delivery matches Some(state)
                && (state is Queued || state is DispatchFenced || state is RecoveryRequired);
            (step is FirstReserved && blocked) || (step is CheckOperation && !blocked)
        }
        InterruptCheck::Operation { installing, dispatch } => {
            let fenced = dispatch matches Some((state, _)) && state is DispatchFenced;
            let recovery = dispatch matches Some((state, _)) && state is RecoveryRequired;
            (step is StatusConflict && installing)
                || (!installing && ((step matches InterruptStep::InProgress(seq) && fenced && seq == dispatch.unwrap().1)
                    || (step matches InterruptStep::RecoveryRequired(seq) && recovery && seq == dispatch.unwrap().1)
                    || (step is CheckParent && !fenced && !recovery)))
        }
    }
}

pub open spec fn turn_memory_bind_result(check: MemoryBind, step: MemoryBindStep) -> bool {
    match check {
        MemoryBind::Start { claim } => (step is ReadCustody && claim) || (step is Done && !claim),
        MemoryBind::Custody { lane, agent } =>
            (step is ReadPolicy && lane && agent) || (step is Conflict && (!lane || !agent)),
        MemoryBind::Policy { execution, policy } =>
            (step is ValidateExecution && execution)
                || (step is ReadPersonal && !execution && policy)
                || (step is ReadCommand && !execution && !policy),
        MemoryBind::Personal { sandbox, personal } =>
            (step is Conflict && (!sandbox || (personal matches Some(owner) && !owner)))
                || (step is Corrupt && sandbox && personal is None)
                || (step is ReadCommand && sandbox && (personal matches Some(owner) && owner)),
        MemoryBind::Parent { continuation, retained } =>
            (step is Bind && !continuation)
                || (step is ValidateParent && continuation && retained)
                || (step is Conflict && continuation && !retained),
        MemoryBind::Bound { execution } => (step is Audit && execution) || (step is Done && !execution),
    }
}

pub open spec fn turn_reconcile_hint_result(
    observed: Option<ReconcileHint<'_>>, step: ReconcileHintStep,
) -> bool {
    let current = observed matches Some(row) && !row.terminal && !row.failure && row.cursor == row.head
        && row.agent@ == row.dispatch_agent@ && row.live && row.generation == Some(row.dispatched_generation)
        && (!row.message || row.active_turn == Some(row.dispatched_turn))
        && (!(row.delivery is WriteConfirmed || row.delivery is ExecutionObserved) || !row.leased);
    let streaming = observed matches Some(row) && row.ordinary_append && row.in_progress && !row.leased
        && !row.failure && row.delivery is ExecutionObserved && row.cursor < row.head
        && row.agent@ == row.dispatch_agent@ && row.live && row.working
        && row.generation == Some(row.dispatched_generation) && row.active_turn == Some(row.dispatched_turn);
    (step is Current && current) || (step is Streaming && streaming)
        || (step is Read && !current && !streaming)
}

pub open spec fn turn_ownership_result(check: OwnershipCheck, step: OwnershipStep) -> bool {
    match check {
        OwnershipCheck::Scope { configured, needs_agent } =>
            (step is Acquire && configured && needs_agent)
                || (step is Ledger && (!configured || !needs_agent)),
        OwnershipCheck::Prompt { owned, message, can_start } => {
            let prompt = owned && message;
            (step is CheckPrompt && prompt && can_start is None)
                || (step is Cooldown && prompt && (can_start matches Some(open) && !open))
                || (step is Ready && (!prompt || (can_start matches Some(open) && open)))
        }
        OwnershipCheck::Reconcile { stale, configured, continuation } => {
            let retry = stale && configured && continuation;
            (step is RetryOwned && retry) || (step is UseResult && !retry)
        }
        OwnershipCheck::Readback { missing, terminal } =>
            (step is Stop && (missing || terminal)) || (step is Pace && !missing && !terminal),
        OwnershipCheck::Refusal { available } => (step is Write && available) || (step is Wait && !available),
    }
}

pub open spec fn turn_reconcile_head_result(
    working: bool, external_wait: Option<bool>, open: bool,
) -> bool {
    open <==> working && (external_wait is None || (external_wait matches Some(waiting) && !waiting))
}

pub open spec fn turn_acquisition_result(
    reply: AcquisitionReply, refusal: Option<&'static str>, step: AcquisitionStep,
) -> bool {
    let default = step matches AcquisitionStep::Wait(reason)
        && ((reply is Missing && reason@ == "no_local_owner"@)
            || (reply is Stale && reason@ == "stale_authority"@)
            || (reply is Incompatible && reason@ == "incompatible_protocol"@)
            || (reply is Invalid && reason@ == "invalid_ownership_record"@)
            || (reply is Unavailable && reason@ == "ownership_unavailable"@));
    (reply is Granted && step is Owned)
        || (reply is TimedOut && (step matches AcquisitionStep::Wait(reason)
            && reason@ == "ownership_timeout"@))
        || (!(reply is Granted || reply is TimedOut)
            && ((refusal is None && default)
                || (refusal matches Some(code) && step matches AcquisitionStep::Wait(reason)
                    && code@ == reason@)))
}

pub open spec fn turn_waiting_at(rows: Seq<ApprovalWait>, index: int) -> bool {
    rows[index].started_at_ms is Some && !rows[index].resolved
}

pub open spec fn turn_approval_wait_result(
    open: bool, rows: &[ApprovalWait], waiting: bool,
) -> bool {
    let pending = exists |i: int| 0 <= i < rows@.len() && #[trigger] turn_waiting_at(rows@, i);
    waiting <==> open && pending
}

pub open spec fn turn_renew_schedule_result(observed: RenewalObservation, step: RenewalAction) -> bool {
    match observed {
        RenewalObservation::Wake { scheduled, remaining } =>
            (step is Poll && scheduled == 0)
                || (step is SleepUntilScheduled && 0 < scheduled && scheduled <= remaining)
                || (step is SleepUntilCutoff && 0 < scheduled && remaining < scheduled),
        RenewalObservation::Confirmed { failures } =>
            (step is Schedule && failures == 0)
                || (step matches RenewalAction::Recovered(count) && failures > 0 && count == failures),
        RenewalObservation::Transient { reply } =>
            (step is Timeout && reply is TimedOut)
                || (step is Unavailable && reply is Unavailable)
                || (step is Stop && (reply is Confirmed || reply is Refused)),
    }
}

pub open spec fn turn_task_at(
    expected: Seq<TaskPart<'_>>, proposed: Seq<TaskPart<'_>>, index: int,
) -> bool {
    let left = expected[index];
    let right = proposed[index];
    match left {
        TaskPart::Header { task, version, turn, verdict, reason, history_incomplete } =>
            right matches TaskPart::Header { task: other, version: observed_version, turn: observed_turn,
                verdict: observed_verdict, reason: observed_reason, history_incomplete: incomplete }
            && task@ == other@ && version == observed_version && turn == observed_turn
            && verdict@ == observed_verdict@ && reason == observed_reason && history_incomplete == incomplete,
        TaskPart::Requirement { id, required, kind, value, revision } =>
            right matches TaskPart::Requirement { id: other, required: observed_required, kind: observed_kind,
                value: observed_value, revision: observed_revision }
            && id@ == other@ && required == observed_required && kind@ == observed_kind@
            && value@ == observed_value@ && revision == observed_revision,
        TaskPart::Step { id } => right matches TaskPart::Step { id: other } && id@ == other@,
        TaskPart::Delivery { id, answer, delivery, verified_at } =>
            right matches TaskPart::Delivery { id: other, answer: observed_answer, delivery: observed_delivery,
                verified_at: observed_at }
            && id@ == other@ && answer@ == observed_answer@ && delivery@ == observed_delivery@
            && verified_at@ == observed_at@,
    }
}

pub open spec fn turn_task_result(expected: &[TaskPart<'_>], proposed: &[TaskPart<'_>], equal: bool) -> bool {
    equal <==> expected@.len() == proposed@.len()
        && (forall |i: int| 0 <= i < expected@.len() ==> #[trigger] turn_task_at(expected@, proposed@, i))
}

pub open spec fn turn_interrupt_evidence_result(evidence: InterruptEvidence<'_>, accepted: bool) -> bool {
    match evidence {
        InterruptEvidence::Missed { completed, delivery, active, turn } =>
            accepted <==> completed && delivery is WriteConfirmed && active != Some(turn),
        InterruptEvidence::Ended {
            interrupt, operation, retained, observed, target, status, failure, observation,
            lease, claim, now, expiry, ready, active, runtime, turn,
        } => {
            let unresolved = operation.delivery is DispatchFenced || operation.delivery is RecoveryRequired;
            let stamp = operation.sequence == retained.sequence && operation.fenced_at@ == retained.fenced_at@
                && operation.generation == retained.generation && operation.turn == retained.turn;
            let same = lease.agent@ == claim.agent@ && lease.command@ == claim.command@
                && lease.holder@ == claim.holder@ && lease.fence == claim.fence;
            let expired = now matches Some(at) && expiry matches Some(end) && at >= end;
            accepted <==> interrupt && unresolved && operation.delivery == observed && stamp
                && retained.delivery is DispatchFenced && target == Some(operation.turn)
                && status is InProgress && !failure
                && (observation is None || observation == Some(LedgerDelivery::DispatchFenced)
                    || observation == Some(observed))
                && same && expired && ready && active is None
                && runtime == Some(operation.generation) && turn == Some(operation.turn)
        }
        InterruptEvidence::Verified { missed, status } =>
            accepted <==> (missed && status == Some(FinishStatus::Completed))
                || (!missed && status == Some(FinishStatus::InProgress)),
    }
}

pub open spec fn turn_deferred_result(source: DeferredSource, action: DeferredAction) -> bool {
    match source {
        DeferredSource::Remaining { retry, now } => {
            let waiting = retry matches Some(end) && now matches Some(at) && at < end;
            action matches DeferredAction::Wait(seconds)
                && (waiting ==> seconds as int == retry.unwrap() as int - now.unwrap() as int)
                && (!waiting ==> seconds == 0)
        }
        DeferredSource::Retry { allowed, clock, stopping, ready, active, attempts, limit, dispatch } => {
            let expired = clock.now matches Some(at) && clock.deadline matches Some(end) && at >= end;
            let available = !stopping && ready && active is None;
            let eligible = allowed && !expired && available && attempts < limit;
            (action is Revoked && !allowed)
                || (action is Expired && allowed && expired)
                || (action is AgentUnavailable && allowed && !expired && !available)
                || (action is AuthorityUnavailable && allowed && !expired && available && attempts >= limit)
                || (action is Corrupt && eligible && !dispatch)
                || (action matches DeferredAction::Requeue(delay) && eligible && dispatch
                    && (attempts == 0 ==> delay == 2) && (attempts == 1 ==> delay == 4)
                    && (attempts == 2 ==> delay == 8) && (attempts == 3 ==> delay == 16)
                    && (attempts == 4 ==> delay == 32) && (attempts == 5 ==> delay == 64)
                    && (attempts == 6 ==> delay == 128) && (attempts >= 7 ==> delay == 256))
        }
    }
}

pub open spec fn turn_worker_result<C>(check: WorkerCheck<'_, C>, step: WorkerStep<C>) -> bool {
    match check {
        WorkerCheck::Pickup { interrupt, status, dispatch, lease, clock } => {
            let free = clock.now is None || lease is None || lease.unwrap() <= clock.now.unwrap();
            let live = clock.now is None || clock.deadline is None || clock.now.unwrap() < clock.deadline.unwrap();
            let usable = interrupt && status is Queued && !dispatch && free && live;
            (step is UsePickup && usable) || (step is Read && !usable)
        }
        WorkerCheck::Missing { funding } => (step is RecheckFunding && funding) || (step is Stop && !funding),
        WorkerCheck::Identity { expected, observed } =>
            (step is Funding && expected@ == observed@) || (step is Corrupt && expected@ != observed@),
        WorkerCheck::Retained { status, dispatch } => {
            let terminal = status is Completed || status is Failed || status is Cancelled;
            (step is Terminal && terminal) || (step is Reconcile && !terminal && dispatch)
                || (step is CheckDelay && !terminal && !dispatch)
        }
        WorkerCheck::Deferred { delay, expired } =>
            (step == WorkerStep::Wait(delay) && !expired && delay > 0)
                || (step is CheckClaim && (expired || delay == 0)),
        WorkerCheck::Awaiting { status, dispatch, lease, now } => {
            let free = now is None || lease is None || lease.unwrap() <= now.unwrap();
            let eligible = status is Queued && !dispatch && free;
            (step is CheckOwner && eligible) || (step is Stop && !eligible)
        }
        WorkerCheck::Owner { followup, interrupt, expired, configured } => {
            let needs = configured && !expired && (followup || interrupt);
            (step is InspectOwner && needs) || (step is CheckReadiness && !needs)
        }
        WorkerCheck::Adoption { ready, deferred } =>
            (step is CheckLocal && ready && !deferred) || (step is Cooldown && (!ready || deferred)),
        WorkerCheck::Readiness { expired } => (step is Timeout && expired) || (step is Authorize && !expired),
        WorkerCheck::Checked { reply } =>
            (step is Prepare && reply is NeedsPreparation)
                || (step is WaitForTurn && (reply is WaitingForActiveTurn || reply is WaitingForAttachment))
                || (step is Retry && reply is Retry) || (step is Acquire && reply is Ready)
                || (step matches WorkerStep::Reject(code) && reply == WorkerReadiness::Reject(code)),
        WorkerCheck::Authority { revival } => (step is Corrupt && revival) || (step is Acquire && !revival),
        WorkerCheck::Scope { available } => (step is Drive && available) || (step is Cooldown && !available),
    }
}

#[verifier::prophetic]
pub open spec fn turn_readback_single_answer<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    pair: ReadbackPair<'a, T>, equal: F,
) -> bool {
    let values = match pair {
        ReadbackPair::Receipt { original, observed, .. } => (original, observed),
        ReadbackPair::Command { original, observed, .. } => (original, observed),
    };
    equal.requires(values) && (equal.ensures(values, true) != equal.ensures(values, false))
}

#[verifier::prophetic]
pub open spec fn turn_readback_result<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    pair: ReadbackPair<'a, T>, equal: F, matches: bool,
) -> bool {
    match pair {
        ReadbackPair::Receipt {
            original, observed, admitted, actual_admission, order, actual_order, cursor, actual_cursor,
        } => {
            let same = admitted@ == actual_admission@ && order == actual_order && cursor == actual_cursor;
            (same && equal.ensures((original, observed), matches)) || (!same && !matches)
        }
        ReadbackPair::Command {
            original, observed, key, actual_key, revision, actual_revision, target, actual_target,
        } => {
            let same = key@ == actual_key@ && revision == actual_revision && target == actual_target;
            (same && equal.ensures((original, observed), matches)) || (!same && !matches)
        }
    }
}

pub open spec fn turn_verification_result(facts: Verification<'_>, step: VerificationStep) -> bool {
    match facts {
        Verification::Prefix { message, first, sequence, turn } => {
            let ordinary = message && !first && sequence as int + 1 == turn as int;
            (step is Invalid && !ordinary) || (step is Corrupt && ordinary && sequence == 0)
                || (step matches VerificationStep::Start(cursor) && ordinary && cursor as int + 1 == sequence as int)
        }
        Verification::Status {
            agent, last, cursor, fence_seen, turn_seen, expected, observed, previous, deferred,
        } => {
            let complete = agent@ == expected.claim.agent@ && last == cursor && fence_seen && turn_seen
                && exact_evidence_key(expected, observed)
                && (previous is None || previous.unwrap() <= cursor) && !deferred;
            (step is Verified && complete) || (step is Corrupt && !complete)
        }
        Verification::Terminal { status, stored, failure, recorded, delivery, observation } => {
            let terminal = status is Completed || status is Failed || status is Cancelled;
            let same = (failure is None && recorded is None)
                || (failure matches Some((code, at)) && recorded matches Some((other, time))
                    && code == other && at@ == time@);
            let exact = terminal && status == stored && same && observation == Some(delivery);
            (step is Match && exact) || (step is Mismatch && !exact)
        }
        Verification::Pending { status } =>
            (step is Retain && status is Completed) || (step is Apply && !(status is Completed)),
    }
}

pub open spec fn turn_profile_skill(expected: TurnProfile<'_>, observed: TurnProfile<'_>, index: int) -> bool {
    let left = expected.skills@[index];
    let right = observed.skills@[index];
    left.source == right.source && left.id@ == right.id@
        && ((left.version is None && right.version is None)
            || (left.version matches Some(a) && right.version matches Some(b) && a@ == b@))
}

pub open spec fn turn_profile_result(expected: TurnProfile<'_>, observed: TurnProfile<'_>, equal: bool) -> bool {
    let model = (expected.model is None && observed.model is None)
        || (expected.model matches Some(left) && observed.model matches Some(right) && left@ == right@);
    equal <==> expected.id@ == observed.id@ && expected.revision == observed.revision
        && expected.digest@ == observed.digest@ && expected.isolated == observed.isolated
        && model && expected.effort == observed.effort && expected.permission == observed.permission
        && expected.prompt@ == observed.prompt@ && expected.skills@.len() == observed.skills@.len()
        && (forall |i: int| 0 <= i < expected.skills@.len() ==> #[trigger] turn_profile_skill(expected, observed, i))
}

pub open spec fn turn_execution_proof_result(facts: ExecutionProof<'_>, allowed: bool) -> bool {
    match facts {
        ExecutionProof::Actor {
            valid, api, ui, sandbox, binding_only, binding, subject, caller, delegated,
            delegation_authority,
        } => {
            let principal = subject matches Some(id) && id@ == caller@;
            let authority = sandbox || (api && binding && binding_only);
            allowed <==> valid && principal && (api || ui) && authority
                && (delegated ==> api && delegation_authority)
        }
        ExecutionProof::Personal { owner, caller, delegated } =>
            allowed <==> !delegated && (owner matches TurnOwner::Person(id) && id@ == caller@),
        ExecutionProof::Guild { valid, launch, message, interrupt } =>
            allowed <==> valid && launch && (message || interrupt),
        ExecutionProof::Grant { admits, interrupts } => allowed <==> admits || interrupts,
        ExecutionProof::Owner { scope, envelope } =>
            allowed <==> (scope matches TurnOwner::Person(left) && envelope matches TurnOwner::Person(right)
                && left@ == right@)
                || (scope matches TurnOwner::Organization(left) && envelope matches TurnOwner::Organization(right)
                    && left@ == right@),
        ExecutionProof::Binding { proof, binding, launch, guild } =>
            allowed <==> proof || (!binding && launch == guild),
    }
}

pub open spec fn turn_timeout_open_result(disposition: ApprovalDisposition, open: bool) -> bool {
    open <==> !(disposition is Terminal || disposition is Superseded)
}

pub open spec fn retained_claim_valid(claim: RetainedClaim<'_>, agent: &str, command: &str) -> bool {
    claim.identity.fence > 0 && claim.holder_has_text
        && claim.identity.agent@ == agent@ && claim.identity.command@ == command@
}

pub open spec fn turn_retained_work_result(work: RetainedWork<'_>, valid: bool) -> bool {
    let observation = work.observation is None
        || (work.observation matches Some(cursor) && work.dispatch matches Some(dispatch)
            && cursor >= dispatch.sequence);
    let terminal = work.status is Completed || work.status is Failed || work.status is Cancelled;
    let lease = work.lease is None || (work.lease matches Some((claim, at))
        && at is Some && !terminal && retained_claim_valid(claim, work.agent, work.command));
    let dispatch = work.dispatch is None || (work.dispatch matches Some(item)
        && retained_claim_valid(item.claim, work.agent, work.command)
        && item.sequence > 0 && item.turn > 0 && item.generation > 0 && item.timestamp is Some);
    let queued = work.status is Queued;
    valid <==> observation && lease && dispatch && (!(work.failure is Some) || work.failure.unwrap() is Some)
        && (queued ==> work.dispatch is None && work.failure is None)
}

pub open spec fn attempt_predecessor(history: AttemptHistory<'_>, index: int) -> u64 {
    if index == 0 { 0 } else { history.attempts@[index - 1].cursor }
}

pub open spec fn turn_retained_attempt(history: AttemptHistory<'_>, index: int) -> bool {
    let row = history.attempts@[index];
    row.claim.agent@ == history.agent@ && row.claim.command@ == history.command@
        && row.claim.fence > 0 && row.claim.holder@.len() > 0 && row.generation > 0
        && row.delivery is DispatchFenced
        && row.operation > attempt_predecessor(history, index)
        && row.turn as int == row.operation as int + 1 && row.cursor > row.turn
        && row.fingerprint@ == history.fingerprint@
        && (row.fenced_at matches Some(fence) && row.failed_at matches Some(failed)
            && row.retry_at matches Some(retry) && fence <= failed
            && 0 < retry as int - failed as int <= 300)
}

pub open spec fn turn_attempt_history_result(history: AttemptHistory<'_>, valid: bool) -> bool {
    valid <==> history.attempts@.len() <= history.limit
        && (history.attempts@.len() == 0 || history.continuation)
        && (forall |i: int| 0 <= i < history.attempts@.len() ==> #[trigger] turn_retained_attempt(history, i))
        && (history.current_operation is None
            || history.current_operation.unwrap() > attempt_predecessor(history, history.attempts@.len() as int))
}

pub open spec fn retained_key_byte(byte: u8) -> bool {
    (b'0' <= byte <= b'9') || (b'a' <= byte <= b'f')
}

pub open spec fn turn_retained_record_result(record: RetainedRecord<'_>, valid: bool) -> bool {
    match record {
        RetainedRecord::Continuation {
            valid: proof, grant, binding_generation, binding_authority, command,
        } => valid <==> proof && grant == Some(binding_generation) && binding_authority
            && (command matches Some(input) && input.append && !input.external_event && !input.has_metadata),
        RetainedRecord::Envelope {
            schema, expected_schema, command, agent, correlation_len, correlation_has_text,
            authority_has_text, policy, grant, replay_principal,
        } => valid <==> schema == expected_schema && command@.len() > 0 && agent@.len() > 0
            && correlation_has_text && correlation_len <= 256 && authority_has_text
            && policy > 0 && grant != Some(0) && replay_principal,
        RetainedRecord::Fingerprint { stored, canonical } => valid <==> stored@ == canonical@,
        RetainedRecord::Receipt { order, admission, message, response } =>
            valid <==> order > 0 && admission is Some && (response is None && !message
                || (response matches Some(id) && id@.len() > 0)),
        RetainedRecord::Lifetime { key, revision, admission, deadline, source_expiry } =>
            valid <==> retained_key_shape(key) && revision > 0
                && (admission matches Some(start) && deadline matches Some(end) && start < end
                    && (source_expiry is None || (source_expiry matches Some(source)
                        && end <= source && end as int - start as int <= 86_400))),
    }
}

pub open spec fn turn_execution_result(check: TurnExecution<'_>, step: TurnExecutionStep<'_>) -> bool {
    match check {
        TurnExecution::Parent { checkpoint, claimed, phase, operation } => {
            let available = !checkpoint && (!claimed || phase is Active);
            (step is Checkpoint && checkpoint)
                || (step is Status && !checkpoint && (claimed && !(phase is Active) || phase is Other))
                || (step is Ready && available && phase is Active)
                || (step is Queue && available && (phase is Paused || phase is Transition && (operation matches Some(admitted) && admitted)))
                || (step is ReadOperation && available && phase is Transition && operation is None)
                || (step is CorruptParent && available && phase is Transition && (operation matches Some(admitted) && !admitted))
        }
        TurnExecution::ParentIdentity { agent_parent, agent_owner, parent } => {
            let exact = parent matches Some((id, owner)) && id@ == agent_parent@ && owner@ == agent_owner@;
            (step is ExactParent && exact) || (step is CorruptParent && !exact)
        }
        TurnExecution::First { delivery, dispatch_only } => {
            let unbegun = delivery is None || delivery == Some(FirstSend::Completed)
                || delivery == Some(FirstSend::Failed);
            let after_write = delivery == Some(FirstSend::WriteConfirmed)
                || delivery == Some(FirstSend::ExecutionObserved);
            let ready = unbegun || (dispatch_only && after_write);
            (step is Ready && ready) || (step is Reserved && !ready)
        }
        TurnExecution::Dispatch { installing, delivery } => {
            let fenced = delivery matches Some((tag, seq)) && tag is DispatchFenced;
            let recovery = delivery matches Some((tag, seq)) && tag is RecoveryRequired;
            (step is Status && installing)
                || (!installing && ((step is Ready && !fenced && !recovery)
                    || (step matches TurnExecutionStep::DispatchInProgress(sequence)
                        && delivery == Some((LedgerDelivery::DispatchFenced, sequence)))
                    || (step matches TurnExecutionStep::DispatchRecovery(sequence)
                        && delivery == Some((LedgerDelivery::RecoveryRequired, sequence)))))
        }
        TurnExecution::Active { permitted, turn } =>
            (step is Status && !permitted)
                || (step is NoActiveTurn && permitted && (turn is None || turn == Some(0)))
                || (step matches TurnExecutionStep::ActiveTurn(active)
                    && permitted && active > 0 && turn == Some(active)),
        TurnExecution::Predecessor { expected, observed } =>
            (step is Ready && expected == observed) || (step is PreviousTurnConflict && expected != observed),
        TurnExecution::Runtime { conversation, generation } => {
            let identified = conversation matches Some(record) && record.has_text;
            (step is MissingConversation && !identified)
                || (step is MissingGeneration && identified && (generation is None || generation == Some(0)))
                || (step matches TurnExecutionStep::Target(id, number)
                    && conversation matches Some(record) && record.has_text && record.id@ == id@
                    && number > 0 && generation == Some(number))
        }
        TurnExecution::Prompt { phase, linear } => {
            let eligible = phase is Ready || (!linear && phase is Paused);
            (step is Ready && eligible) || (step is Status && !eligible)
        }
        TurnExecution::Message { phase, queues, funded, metadata, task } => {
            let queued = queues || phase is Paused;
            let checkpoint = queued && funded;
            let unsupported = queued && (metadata || task);
            let available = !checkpoint && !unsupported;
            (step is Checkpoint && checkpoint) || (step is MetadataUnsupported && !checkpoint && unsupported)
                || (step is Queue && available && (phase is Paused || phase is Ready && queues))
                || (step is Bind && available && phase is Ready && !queues)
                || (step is Status && available && phase is Other)
        }
        TurnExecution::BindReply { conflict } =>
            (step is RetryBind && conflict) || (step is ReturnError && !conflict),
        TurnExecution::Attachment { claimed, reply } => {
            let missing = reply is NotFound || reply is StaleGeneration;
            (step is RecoverAttachment && claimed && missing)
                || (step is RuntimeUnavailable && (reply is Unavailable || !claimed && missing))
        }
    }
}

#[verifier::prophetic]
pub open spec fn turn_completed_entry_single_answer<'tag, T, F: Fn(&'tag T, &'tag T) -> bool>(
    observed: &'tag T, completed: &'tag T, same_kind: F,
) -> bool {
    same_kind.requires((observed, completed))
        && (same_kind.ensures((observed, completed), true)
            != same_kind.ensures((observed, completed), false))
}

#[verifier::prophetic]
pub open spec fn turn_completed_entry_result<'entry, 'tag, T, F: Fn(&'tag T, &'tag T) -> bool>(
    agent: &'entry str, turn: Option<u64>, observed: &'tag T, completed: &'tag T, same_kind: F,
    result: Option<(&'entry str, u64)>,
) -> bool {
    let completion = same_kind.ensures((observed, completed), true);
    match turn {
        Some(sequence) => (completion && result == Some((agent, sequence)))
            || (!completion && result is None),
        None => result is None,
    }
}

pub open spec fn retained_key_matches_result(key: &[u8], valid: bool) -> bool {
    valid <==> retained_key_shape(key)
}

pub open spec fn retained_key_shape(key: &[u8]) -> bool {
    key@.len() == 64 && (forall |i: int| 0 <= i < key@.len() ==> #[trigger] retained_key_byte(key@[i]))
}

pub open spec fn artifact_control_at(artifact: &[u8], i: int) -> bool {
    let byte = artifact@[i];
    byte < 32 || byte == 127 || (byte == 0xc2 && i + 1 < artifact@.len()
        && 0x80 <= artifact@[i + 1] <= 0x9f)
}

pub open spec fn continuation_fields(parent: &str, response: &str, fingerprint: &[u8],
    binding_generation: u64, source_generation: Option<u64>, source_expiry: i64, artifact: &[u8],
) -> bool {
    parent@.len() > 0 && response@.len() > 0 && retained_key_shape(fingerprint)
        && binding_generation > 0 && source_generation != Some(0) && source_expiry > 0
        && 0 < artifact@.len() <= 128
}

pub open spec fn turn_continuation_validation_result(input: ContinuationValidation<'_>, valid: bool) -> bool {
    match input {
        ContinuationValidation::Header {
            parent, response, fingerprint, binding_generation, source_generation,
            source_expiry, artifact, proof_object,
        } => valid <==> continuation_fields(parent, response, fingerprint, binding_generation,
            source_generation, source_expiry, artifact) && proof_object
            && (forall |i: int| 0 <= i < artifact@.len() ==> !#[trigger] artifact_control_at(artifact, i)),
        ContinuationValidation::Encoded(bytes) => valid <==> bytes is Some && bytes.unwrap() <= 16_384,
    }
}

pub open spec fn canonical_metadata_at(entries: &[(usize, usize)], i: int) -> bool {
    entries@[i].0 <= 64 && entries@[i].1 <= 512
}

pub open spec fn turn_canonical_command_result(
    input: CanonicalInput<'_>, result: Result<(), CanonicalRefusal>,
) -> bool {
    match input {
        CanonicalInput::Metadata(entries) => {
            let fits = entries@.len() <= 16
                && (forall |i: int| 0 <= i < entries@.len() ==> #[trigger] canonical_metadata_at(entries, i));
            (result == Ok(()) && fits) || (result == Err(CanonicalRefusal::Metadata) && !fits)
        }
        CanonicalInput::Order(order) => {
            let previous_invalid = order == CanonicalOrder::At(Some(0))
                || (order matches CanonicalOrder::Latest(sequence)
                    && (sequence == 0 || sequence > i64::MAX as u64));
            let interrupted_invalid = order matches CanonicalOrder::Interrupted(sequence)
                && (sequence == 0 || sequence > i64::MAX as u64);
            (result == Ok(()) && !previous_invalid && !interrupted_invalid)
                || (result == Err(CanonicalRefusal::PreviousTurn) && previous_invalid)
                || (result == Err(CanonicalRefusal::InterruptedTurn) && interrupted_invalid)
        }
        CanonicalInput::Steer { task, external } =>
            (result == Err(CanonicalRefusal::SteerTask) && task)
                || (result == Err(CanonicalRefusal::SteerEvent) && !task && external)
                || (result == Ok(()) && !task && !external),
    }
}

pub open spec fn turn_answer_context_result(
    check: AnswerContextCheck<'_>, step: AnswerContextStep<'_>,
) -> bool {
    match check {
        AnswerContextCheck::Stored { answer, predecessor } =>
            (step is Absent && answer is None)
                || (step is Invalid && answer is Some && predecessor is None)
                || (step matches AnswerContextStep::Parse { turn, value }
                    && predecessor == Some(turn) && answer == Some(value)),
        AnswerContextCheck::Decimal { stored, decoded } => {
            let canonical = decoded matches Some((sequence, formatted)) && stored@ == formatted@;
            (step is Invalid && !canonical)
                || (step matches AnswerContextStep::Validate(sequence)
                    && decoded matches Some((observed, formatted)) && sequence == observed
                    && stored@ == formatted@)
        }
    }
}

pub open spec fn turn_claimed_ledger_result<T, E>(
    check: &ClaimedLedger<T, E>, result: Result<T, ClaimedLedgerRefusal>,
) -> bool {
    match check {
        ClaimedLedger::Validated { validation, value } =>
            (validation is Ok && result == Ok(*value))
                || (validation is Err && result == Err(ClaimedLedgerRefusal::Corrupt)),
        ClaimedLedger::Lease(claim) =>
            (claim matches Some(value) && result == Ok(*value))
                || (claim is None && result == Err(ClaimedLedgerRefusal::Conflict)),
        ClaimedLedger::Held { validation, claim, dispatched } =>
            (validation is Ok && !*dispatched && result == Ok(*claim))
                || ((validation is Err || *dispatched) && result == Err(ClaimedLedgerRefusal::Conflict)),
        ClaimedLedger::Effective(value) =>
            (value matches Ok(command) && result == Ok(*command))
                || (value is Err && result == Err(ClaimedLedgerRefusal::Conflict)),
    }
}

pub open spec fn turn_deferred_write_result<C, D>(input: &DeferredWrite<'_, C, D>, plan: DeferredWritePlan<'_, C, D>) -> bool {
    match input {
        DeferredWrite::Decision { action, codes, now } => match action {
            DeferredAction::Revoked => plan == (DeferredWritePlan::Record { code: codes.revoked, at: *now }),
            DeferredAction::Expired => plan == (DeferredWritePlan::Record { code: codes.expired, at: *now }),
            DeferredAction::AgentUnavailable => plan == (DeferredWritePlan::Record { code: codes.agent, at: *now }),
            DeferredAction::AuthorityUnavailable => plan == (DeferredWritePlan::Record { code: codes.authority, at: *now }),
            DeferredAction::Requeue(delay) => plan == DeferredWritePlan::ReadAttempt(*delay),
            DeferredAction::Wait(_) | DeferredAction::Corrupt => plan is Corrupt,
        },
        DeferredWrite::Taken(dispatch) =>
            (dispatch matches Some(value) && plan == DeferredWritePlan::ReadFailure(*value))
                || (dispatch is None && plan is Corrupt),
        DeferredWrite::Attempt { dispatch, failure, original_time, fingerprint, cursor, delay } => {
            let valid = failure matches Some(at) && *at as int + *delay as int <= u64::MAX;
            (plan is Corrupt && !valid)
                || (plan matches DeferredWritePlan::Append { dispatch: original, at, fingerprint: retained, cursor: failure_cursor, retry_at }
                    && *dispatch == original && at == *original_time && retained == *fingerprint
                    && failure_cursor == *cursor && (failure matches Some(failed)
                        && retry_at as int == *failed as int + *delay as int))
        }
    }
}

pub open spec fn turn_retained_credit_result<T, E>(
    read: &RetainedCreditRead<T, E>, result: Result<T, RetainedCreditRefusal<E>>,
) -> bool {
    match read {
        RetainedCreditRead::Decode(decoded) =>
            (decoded matches Ok(value) && result == Ok(*value))
                || (decoded is Err && result == Err(RetainedCreditRefusal::Corrupt)),
        RetainedCreditRead::RequireBinding(plan) =>
            (plan matches Ok(Some(value)) && result == Ok(*value))
                || (plan matches Err(error) && result == Err(RetainedCreditRefusal::Binding(*error)))
                || (plan matches Ok(None) && result == Err(RetainedCreditRefusal::Corrupt)),
        RetainedCreditRead::Identity { matches, value } =>
            (*matches && result == Ok(*value))
                || (!*matches && result == Err(RetainedCreditRefusal::Corrupt)),
    }
}

pub open spec fn turn_evidence_custody_result<T, E>(input: &EvidenceCustody<T, E>, plan: EvidenceCustodyPlan<T, E>) -> bool {
    match input {
        EvidenceCustody::Prefix { original, choice } =>
            (choice matches VerificationStep::Start(cursor) && plan == (EvidenceCustodyPlan::Prefix { original: *original, cursor: *cursor }))
                || (choice is Invalid && plan is Invalid)
                || (!(choice is Start || choice is Invalid) && plan is Corrupt),
        EvidenceCustody::Status { original, choice } =>
            (choice is Verified && plan == EvidenceCustodyPlan::Verified(*original))
                || (!(choice is Verified) && plan is Corrupt),
        EvidenceCustody::Qualified { source, allowed } =>
            (*allowed && plan == EvidenceCustodyPlan::Verified(*source)) || (!*allowed && plan is None),
        EvidenceCustody::End { source, observed, kind } => {
            let exact = (kind is MissedWrite && observed == &Ok(FinishStatus::Completed))
                || (kind is EndedDispatch && observed == &Ok(FinishStatus::InProgress));
            (plan == EvidenceCustodyPlan::Verified(*source) && exact)
                || (observed is Ok && plan is None && !exact)
                || (observed matches Err(original) && plan == EvidenceCustodyPlan::Refused(*original))
        }
        EvidenceCustody::Pending { fold, choice } =>
            (choice == &Ok(VerificationStep::Retain) && plan is Retain)
                || (choice is Ok && choice != &Ok(VerificationStep::Retain) && plan == EvidenceCustodyPlan::Apply(*fold))
                || (choice matches Err(original) && plan == EvidenceCustodyPlan::Refused(*original)),
    }
}

pub open spec fn turn_pending_skill_at(rows: &[TurnSkillState], index: int) -> bool {
    rows@[index] is Pending
}

pub open spec fn turn_pending_skill_result(rows: &[TurnSkillState], blocked: bool) -> bool {
    blocked <==> exists |i: int| 0 <= i < rows@.len() && #[trigger] turn_pending_skill_at(rows, i)
}

pub open spec fn turn_canonical_content_result(check: ContentCheck<'_>, action: ContentAction) -> bool {
    match check {
        ContentCheck::Count(count) =>
            (action is Read && 0 < count <= 32) || (action is InvalidCount && (count == 0 || count > 32)),
        ContentCheck::Text { state, text_bytes, meaningful, follows_text, limit } => {
            let bytes = state.bytes as int + text_bytes as int;
            let fits = bytes <= limit;
            (action is TooLarge && !fits)
                || (action is ReadText && fits && meaningful is None)
                || (meaningful matches Some(has_text) && fits && (
                    (action matches ContentAction::Merge(next) && follows_text && next.bytes as int == bytes
                        && next.meaningful == (state.meaningful || has_text) && next.external == state.external)
                    || (action matches ContentAction::Append(next) && !follows_text && next.bytes as int == bytes
                        && next.meaningful == (state.meaningful || has_text) && next.external == state.external)))
        }
        ContentCheck::Event(state) =>
            (action is RepeatedEvent && state.external) || (action is Read && !state.external),
        ContentCheck::EventBytes { state, reference_bytes } => {
            let bytes = state.bytes as int + reference_bytes as int;
            (action is TooLarge && bytes > usize::MAX)
                || (action matches ContentAction::Append(next) && bytes <= usize::MAX
                    && next.bytes as int == bytes && next.meaningful == state.meaningful && next.external)
        }
        ContentCheck::Attachment { state, id_ok, media_ok, has_slash, fingerprint, size } => {
            let fits = id_ok && media_ok && has_slash && retained_key_shape(fingerprint) && size > 0;
            (action is InvalidAttachment && !fits)
                || (action matches ContentAction::Append(next) && fits
                    && next.bytes == state.bytes && next.external == state.external && next.meaningful)
        }
        ContentCheck::Finish { state, task, limit } =>
            (action is TooLarge && state.bytes > limit)
                || (action is Empty && state.bytes <= limit && !state.meaningful)
                || (action is EventTask && state.bytes <= limit && state.meaningful && state.external && task)
                || (action is ValidateTask && state.bytes <= limit && state.meaningful && (!state.external || !task)),
    }
}
}
