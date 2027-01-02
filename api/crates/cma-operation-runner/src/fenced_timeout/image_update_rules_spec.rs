use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn start_target_result<P, E>(
    read: Result<Option<P>, E>,
    plan: Result<StartTarget<P>, E>,
) -> bool {
    match plan {
        Ok(StartTarget::Replay(retained)) => read == Ok(Some(retained)),
        Ok(StartTarget::ReadOriginalStop) => read == Ok(None),
        Err(error) => read == Err(error),
    }
}

pub open spec fn original_stop_result<S, E>(
    observed: Result<Option<S>, E>,
    plan: Result<OriginalStop, E>,
) -> bool {
    match plan {
        Ok(OriginalStop::ReserveTarget) => observed matches Ok(Some(_)),
        Ok(OriginalStop::SuspendThenReserve) => observed == Ok(None),
        Err(error) => observed == Err(error),
    }
}


pub open spec fn target_stop_result<P, E>(
    closed_launch: Option<P>,
    observed: Result<(), E>,
    plan: TargetStop<P>,
) -> bool {
    match plan {
        TargetStop::OriginalAlreadyStopped { closed_launch: retained } =>
            observed is Ok && retained == closed_launch,
        TargetStop::StopTarget { closed_launch: retained } =>
            observed is Err && closed_launch == Some(retained),
        TargetStop::StopOriginal =>
            observed is Err && closed_launch is None,
    }
}


pub open spec fn anchor_budget_result(deadline: i64, now: i64, remaining: Option<u64>) -> bool {
    let interval = deadline as int - now as int;
    match remaining {
        Some(ms) => 0 < interval && interval <= i64::MAX as int && ms as int == interval,
        None => interval <= 0 || (i64::MAX as int) < interval,
    }
}

pub open spec fn anchor_attempt_result<R, Delay, Wake>(
    attempt: Option<Result<R, PhaseBError<Delay, Wake>>>,
    next: AnchorNext<R>,
) -> bool {
    match next {
        AnchorNext::PublishReopen(receipt) => attempt == Some(Ok(receipt)),
        AnchorNext::Yield => attempt matches Some(Err(PhaseBError::CustodyLost)),
        AnchorNext::RetainedRuntimeUnverified =>
            attempt matches Some(Err(PhaseBError::RetainedRuntimeUnverified)),
        AnchorNext::ReadServerTime => attempt is None ||
            (attempt matches Some(Err(error)) && !(error is CustodyLost || error is RetainedRuntimeUnverified)),
    }
}


pub open spec fn anchor_park_result<P, Delay, Wake>(
    source_stop: Result<(), PhaseBError<Delay, Wake>>,
    original_generation: Option<u64>,
    source_generation: u64,
    closed_launch: Option<P>,
    plan: AnchorPark<PhaseBError<Delay, Wake>>,
) -> bool {
    match plan {
        AnchorPark::KeepOriginal =>
            source_stop is Ok && original_generation == Some(source_generation),
        AnchorPark::ParkSource =>
            source_stop is Ok && original_generation != Some(source_generation),
        AnchorPark::SuspendAnchor =>
            (source_stop matches Err(error) && !(error is CustodyLost)) && closed_launch is Some,
        AnchorPark::Refuse(error) =>
            source_stop == Err(error) && (error is CustodyLost || closed_launch is None),
    }
}


pub open spec fn park_decision_result<P, E>(
    predecessor: P, reservation: Result<bool, E>, decision: ParkDecision<P, E>,
) -> bool {
    match decision {
        ParkDecision::Park(retained) => (reservation matches Ok(held) && held) && retained == predecessor,
        ParkDecision::Yield => reservation matches Ok(held) && !held,
        ParkDecision::Refuse(error) => reservation == Err(error),
    }
}

pub open spec fn anchor_deadline_result(now: i64, operation_deadline: i64, deadline: Option<i64>) -> bool {
    let last_boot = now as int + 60_000;
    let cleanup = operation_deadline as int - 15_000;
    let last_cleanup = if cleanup < 1 { 1 } else { cleanup };
    match deadline {
        None => now <= 0 || operation_deadline <= 0 || last_boot > i64::MAX as int,
        Some(end) => now > 0 && operation_deadline > 0 && last_boot <= i64::MAX as int
            && end as int <= last_boot && end as int <= last_cleanup
            && (end as int == last_boot || end as int == last_cleanup),
    }
}

pub open spec fn image_leg_result(kind: MajorOpKind, phase: OpExecPhase, leg: Option<ImageLeg>) -> bool {
    &&& (leg is None <==> !(kind is UpdateSandboxImage))
    &&& (leg matches Some(ImageLeg::Target) <==> kind is UpdateSandboxImage && phase is Executing)
    &&& (leg matches Some(ImageLeg::Anchor) <==> kind is UpdateSandboxImage && phase is FencingRollback)
}

pub open spec fn image_reopen_receipt_result(leg: Option<ImageLeg>, rollback: bool, allowed: bool) -> bool {
    allowed <==> (leg matches Some(ImageLeg::Target) && !rollback)
        || (leg matches Some(ImageLeg::Anchor) && rollback)
}

pub open spec fn image_recovery_outcome_result<T, Delay, Wake>(
    observed: Result<Option<T>, PhaseBError<Delay, Wake>>,
    result: Result<Option<T>, ImageRecoveryError>,
) -> bool {
    match observed {
        Ok(receipt) => result == Ok(receipt),
        Err(PhaseBError::CustodyLost | PhaseBError::RetryAfter(_) | PhaseBError::RetryNativeHomeAt { .. }) =>
            result == Ok(None),
        Err(PhaseBError::RetainedRuntimeUnverified) => result == Err(ImageRecoveryError::Unverified),
        Err(PhaseBError::Fatal | PhaseBError::CreateCredentialExpiry) => result == Err(ImageRecoveryError::FinalityRequired),
    }
}

pub open spec fn image_quiescence_required_result(quiescence: Option<bool>, required: bool) -> bool {
    required <==> (quiescence matches Some(present) && !present)
}

pub open spec fn image_recovery_claim_result<'a>(
    kind: MajorOpKind, sandbox: &str, target: ReceiverQuiescence<'a>,
    claim: Option<(&'a str, &'a str)>,
) -> bool {
    let eligible = target matches ReceiverQuiescence::Allocation { id, claim: original, controller }
        && kind is UpdateSandboxImage && id@ == sandbox@ && original is Some && controller is None;
    &&& (claim is Some <==> eligible)
    &&& (claim is Some ==> (target matches ReceiverQuiescence::Allocation { claim: original, .. }
        && claim == original))
}

pub open spec fn image_recovery_source_result(
    operation: &str, claim: (&str, &str), source: ImageRecoverySource<'_>,
    read: ImageRecoveryRead<'_>, step: ImageRecoveryStep,
) -> bool {
    let same_name = match (source.retained.sandbox_name, source.receipt.sandbox_name) {
        (None, None) => source.retained.sandbox_name is None && source.receipt.sandbox_name is None,
        (Some(stored), Some(received)) => stored@ == received@,
        _ => source.retained.sandbox_name is None && source.receipt.sandbox_name is None,
    };
    let qualified = source.validated && source.operation@ == operation@ && !source.running
        && source.original && claim.0@.len() > 0 && claim.1@.len() > 0
        && source.retained.uid@ == claim.0@ && source.version@ == claim.1@
        && source.retained.uid@ == source.receipt.uid@ && source.same_request
        && source.retained.name@ == source.receipt.name@ && same_name;
    let exact_home = read matches ImageRecoveryRead::Observed(Some(home)) && home@ == source.home@;
    match step {
        ImageRecoveryStep::ReadHome => qualified && read is Pending,
        ImageRecoveryStep::Admit => qualified && exact_home,
        ImageRecoveryStep::Refuse => !qualified || !(read is Pending || exact_home),
    }
}

pub open spec fn image_recovery_fence_result(
    kind: MajorOpKind, phase: OpExecPhase, sandbox: &str, parent: &str, origin: u64,
    observed: Option<u64>, allowed: bool,
) -> bool {
    allowed <==> sandbox@ == parent@ && kind is UpdateSandboxImage && phase is Executing
        && observed == Some(origin)
}

pub open spec fn image_finality_result<P>(
    admitted: ImageIdentity<'_>,
    stopped: ImageIdentity<'_>,
    original_generation: u64,
    suspended_generation: u64,
    closed_launch: Option<&P>,
    accepted: bool,
) -> bool {
    accepted <==> (
        admitted.operation@ == stopped.operation@
        && admitted.origin == stopped.origin
        && admitted.runtime@ == stopped.runtime@
        && admitted.target_generation == stopped.target_generation
        && (suspended_generation == original_generation
            || (closed_launch is Some && suspended_generation == stopped.target_generation))
    )
}

pub open spec fn image_event_result(
    before: SandboxStatus, after: SandboxStatus, rollback: bool, image: Option<&str>,
    event: ImageUpdateEvent<'_>,
) -> bool {
    let rotated = before is Rotating && after is Active && !rollback;
    let has_image = image matches Some(value) && value@.len() > 0;
    &&& (event is StatusOnly <==> !rotated)
    &&& (event is MissingImage <==> rotated && !has_image)
    &&& (event matches ImageUpdateEvent::Rotated(saved) ==> rotated && has_image && image == Some(saved))
}

pub open spec fn permit_source_result(kind: ImagePermitKind, source: PermitSource) -> bool {
    &&& (source is Original <==> kind is SuspendOriginal || kind is SuspendRollbackSource || kind is StartTarget)
    &&& (source is Target <==> kind is SuspendTarget)
    &&& (source is Suspended <==> kind is StartAnchor)
    &&& (source is Anchor <==> kind is SuspendAnchor)
}

pub open spec fn permit_generation_result<E>(
    source: PermitSource, original: Result<u64, E>, target: u64,
    anchor: Option<PermitAnchorGenerations>, missing: E, result: Result<u64, E>,
) -> bool {
    &&& (source is Original ==> result == original)
    &&& (source is Target ==> result == Ok(target))
    &&& (source is Suspended ==> result == match anchor {
        Some(leg) => Ok(leg.suspended_generation),
        None => Err(missing),
    })
    &&& (source is Anchor ==> result == match anchor {
        Some(leg) => Ok(leg.generation),
        None => Err(missing),
    })
}

pub open spec fn refresh_guard_result(
    kind: ImagePermitKind, running: bool, recovery: Option<(bool, bool)>, later: LaterEffects,
    guard: Option<RefreshGuard>,
) -> bool {
    let unlaunched = (recovery matches Some((boot, stopped)) && !boot && stopped) && !running;
    let source = kind is SuspendOriginal || kind is SuspendRollbackSource;
    let target = kind is SuspendTarget;
    &&& (guard matches Some(RefreshGuard::BeforeRollback) <==> target && !later.rollback && !later.anchor_launch)
    &&& (guard matches Some(RefreshGuard::BeforeLaunch) <==> source && unlaunched && !later.target_launch && !later.anchor_launch)
    &&& (guard is None <==> later.anchor_launch || !(target && !later.rollback || source && unlaunched && !later.target_launch))
}

pub open spec fn reuse_permit_result<P>(kind: ImagePermitKind, prior: Option<P>, result: Result<P, Option<P>>) -> bool {
    &&& (result is Ok <==> prior is Some && !(kind is SuspendTarget))
    &&& (result matches Ok(saved) ==> prior == Some(saved))
    &&& (result is Err ==> result == Err(prior))
}

pub open spec fn confirmed_image_permit_result<P>(
    observed: Confirmed<Option<P>>, result: Result<Option<P>, ()>,
) -> bool {
    match observed {
        Confirmed::Applied(pin) | Confirmed::Replayed(pin) => result == Ok(pin),
        Confirmed::StaleFence | Confirmed::Superseded => result is Err,
    }
}

pub open spec fn confirmed_image_write_result<P>(
    observed: Confirmed<Option<P>>, result: Option<P>,
) -> bool {
    match observed {
        Confirmed::Applied(value) | Confirmed::Replayed(value) => result == value,
        Confirmed::StaleFence | Confirmed::Superseded => result is None,
    }
}

pub open spec fn image_effect_failure_result(
    error: ImageEffectFailure, unpublished: bool, decision: ImageEffectDecision,
) -> bool {
    match decision {
        ImageEffectDecision::CustodyLost => error is StaleFence || error is Conflict || error is NotFound,
        ImageEffectDecision::RetryAfterSeconds(seconds) =>
            seconds == 1 && (error is Unavailable || error is Refused && unpublished),
        ImageEffectDecision::Fatal => error is Refused && !unpublished,
    }
}

pub open spec fn prepared_image_permit_result<P, T, E>(
    prior: Option<P>, prepared: Result<T, E>, drift: bool, plan: Result<PreparedImagePermit<P, T>, E>,
) -> bool {
    let reuse = drift && prior is Some && prepared is Err;
    match plan {
        Ok(PreparedImagePermit::Retain(pin)) => reuse && prior == Some(pin),
        Ok(PreparedImagePermit::Prepare { transition, prior: previous }) =>
            prepared == Ok(transition) && previous == prior,
        Err(error) => !reuse && prepared == Err(error),
    }
}

pub open spec fn original_suspend_result<R>(
    recovery: Option<(R, bool)>, quiescent: bool, plan: OriginalSuspend<R>,
) -> bool {
    match plan {
        OriginalSuspend::Ordinary => recovery is None || (recovery matches Some((_, boot)) && quiescent && boot),
        OriginalSuspend::Retry => recovery is Some && !quiescent,
        OriginalSuspend::Inspect(state) => recovery matches Some((saved, boot))
            && quiescent && saved == state && !boot,
    }
}

pub open spec fn unpublished_suspend_result<P>(
    prior: Option<P>, stopped: bool, plan: UnpublishedSuspend<P>,
) -> bool {
    match plan {
        UnpublishedSuspend::Stopped => prior is Some && stopped,
        UnpublishedSuspend::Refresh(permit) => prior == Some(permit) && !stopped,
        UnpublishedSuspend::Reserve => prior is None,
    }
}

pub open spec fn inspect_image_predecessor_result(action: RuntimeTransitionAction, inspect: bool) -> bool {
    inspect <==> action is Resume
}

pub open spec fn image_permit_request_result<P>(prior: Option<P>, proposed: P, request: ImagePermitRequest<P>) -> bool {
    match request {
        ImagePermitRequest::Reserve(permit) => prior is None && permit == proposed,
        ImagePermitRequest::Refresh { prior: previous, proposed: permit } =>
            prior == Some(previous) && permit == proposed,
    }
}

pub open spec fn stopped_provider_result<P>(
    generation: u64, image: Option<&str>,
    observed: Option<StoppedProvider<'_, P>>, selected: Option<(P, &str)>,
) -> bool {
    let eligible = observed matches Some(provider)
        && provider.generation == generation
        && (image matches Some(expected) && expected@ == provider.image@);
    &&& (selected is Some <==> eligible)
    &&& (observed matches Some(provider) && (selected is Some ==> selected == Some((provider.source, provider.home)))
        || observed is None)
}

pub open spec fn stopped_home_result<P>(source: (P, &str), home: Option<&str>, selected: Option<P>) -> bool {
    &&& (selected is Some <==> (home matches Some(expected) && expected@ == source.1@))
    &&& (selected is Some ==> selected == Some(source.0))
}

pub open spec fn prepared_predecessor_result(
    uid: &str, version: &str, source_uid: &str, source_version: &str, result: bool,
) -> bool {
    result <==> uid@ == source_uid@ && version@ == source_version@
}

pub open spec fn unpublished_source_result(observed: Option<UnpublishedSource>, retained: bool) -> bool {
    retained <==> (observed matches Some(source)
        && source.recovery && source.home && source.suspended && !source.running)
}

pub open spec fn unpublished_continuation_result(
    source: Option<UnpublishedSource>, held: PermitPin<'_>, read: UnpublishedPermit<'_>,
    step: UnpublishedStep,
) -> bool {
    let eligible = unpublished_source_result(source, !(step is Refuse));
    match step {
        UnpublishedStep::ReadPermit => eligible && read is Pending,
        UnpublishedStep::Suspend => eligible && (read matches UnpublishedPermit::Observed(current)
            && exact_permit_result(held, current, step is Suspend)),
        UnpublishedStep::Refuse => unpublished_source_result(source, step is Suspend)
            || read is Missing
            || (read matches UnpublishedPermit::Observed(current)
                && exact_permit_result(held, current, step is Suspend)),
    }
}

pub open spec fn same_pin(left: PermitPin<'_>, right: PermitPin<'_>) -> bool {
    let a = left.transition;
    let b = right.transition;
    let predecessor = (left.predecessor is None && right.predecessor is None) ||
        (left.predecessor matches Some(source) && right.predecessor matches Some(retained)
            && source.uid@ == retained.uid@ && source.version@ == retained.version@
            && source.generation == retained.generation && source.home@ == retained.home@
            && source.image@ == retained.image@ && source.request@ == retained.request@
            && source.journal_recovery == retained.journal_recovery);
    (a.operation@ == b.operation@ && a.runtime@ == b.runtime@
        && a.generation == b.generation && a.action == b.action
        && a.uid@ == b.uid@ && a.version@ == b.version@ && predecessor)
}

pub open spec fn exact_permit_result(left: PermitPin<'_>, right: PermitPin<'_>, same: bool) -> bool {
    same <==> same_pin(left, right)
}

pub open spec fn permit_transition_result<T>(
    expected: TransitionBinding<'_>, observed: TransitionPin<'_>, source: Option<T>,
    result: Result<Option<T>, ()>,
) -> bool {
    let valid = expected.operation@ == observed.operation@ && expected.runtime@ == observed.runtime@
        && expected.generation == observed.generation && expected.uid@ == observed.uid@
        && observed.version@.len() > 0 && expected.action == observed.action
        && (source is Some <==> expected.action is Resume);
    match result {
        Ok(pin) => valid && pin == source,
        Err(_) => !valid,
    }
}

pub open spec fn launch_source_result(
    transition: TransitionPin<'_>, source: LaunchSource<'_>, home: &str,
    target_generation: u64, original_image: &str, target_image: &str, accepted: bool,
) -> bool {
    accepted <==> (
        source.generation == transition.generation
        && source.uid@ == transition.uid@
        && source.version@ == transition.version@
        && source.home@ == home@
        && (source.generation == target_generation ==> source.image@ == target_image@)
        && (source.generation != target_generation ==> source.image@ == original_image@)
    )
}

pub open spec fn permit_write_result(
    stored: Option<PermitPin<'_>>, prior: Option<PermitPin<'_>>,
    proposed: Option<PermitPin<'_>>, plan: PermitWrite,
) -> bool {
    let replacement = plan is CheckReplacement || plan is MissingProposal;
    &&& (plan is Insert <==> stored is None && prior is None && proposed is Some)
    &&& (plan is CheckReplacement <==> replacement && proposed is Some)
    &&& (plan is Replay ==> prior is None)
    &&& (replacement ==> prior is Some && stored is Some)
    &&& (prior is None && proposed is None ==> plan is Replay)
    &&& (prior is Some && stored is None ==> plan is Superseded)
    &&& match (stored, prior, proposed) {
        (Some(pin), Some(previous), _) => exact_permit_result(pin, previous, replacement),
        (Some(pin), None, Some(candidate)) => exact_permit_result(pin, candidate, plan is Replay),
        _ => !replacement,
    }
}

pub open spec fn entry_pin<P>(entry: Option<PermitEntry<'_, P>>) -> Option<PermitPin<'_>> {
    match entry {
        Some(value) => Some(value.pin),
        None => None,
    }
}

pub open spec fn permit_change_result<P, E>(
    revision: PermitRevision<'_, P>, kind: ImagePermitKind, running: bool,
    recovery: Option<(bool, bool)>, later: LaterEffects, validation: Result<(), E>,
    plan: Result<PermitChange<'_, P>, E>,
) -> bool {
    let stored = entry_pin(revision.stored);
    let prior = entry_pin(revision.prior);
    let proposed = entry_pin(revision.proposed);
    let changing = permit_write_result(stored, prior, proposed, PermitWrite::CheckReplacement);
    let blocked = refresh_guard_result(kind, running, recovery, later, None);
    let eligible = exists |guard: RefreshGuard| refresh_guard_result(kind, running, recovery, later, Some(guard));
    let replay = plan matches Ok(PermitChange::Replay(_));
    match plan {
        Err(error) => changing && eligible && validation == Err(error),
        Ok(PermitChange::Superseded) => permit_write_result(stored, prior, proposed, PermitWrite::Superseded)
            || changing && blocked,
        Ok(PermitChange::MissingProposal) => permit_write_result(stored, prior, proposed, PermitWrite::MissingProposal),
        Ok(PermitChange::Insert(permit)) => permit_write_result(stored, prior, proposed, PermitWrite::Insert)
            && (revision.proposed matches Some(next) && next.value == permit),
        Ok(PermitChange::Replay(value)) => value == match revision.stored {
            Some(entry) => Some(entry.value),
            None => None,
        } && (permit_write_result(stored, prior, proposed, PermitWrite::Replay)
            || (prior matches Some(previous) && proposed matches Some(next)
                && changing && eligible && validation is Ok
                && exact_permit_result(next, previous, replay))),
        Ok(PermitChange::Replace { prior: old, permit, guard }) => changing && validation is Ok
            && refresh_guard_result(kind, running, recovery, later, Some(guard))
            && (revision.prior matches Some(previous) && revision.proposed matches Some(next)
                && old == previous.value && permit == next.value
                && exact_permit_result(next.pin, previous.pin, replay)),
    }
}

pub open spec fn image_target_read_result(
    operation: &str, origin: u64, generation: u64, target: ImageTargetRead<'_>, accepted: bool,
) -> bool {
    accepted <==> target.operation@ == operation@ && target.origin == origin
        && target.generation == generation && target.immutable_target
        && (target.rollback_image matches Some(image) && image@ == target.original_image@)
}

pub open spec fn stored_anchor_result(target: u64, generation: u64, deadline: i64, valid: bool) -> bool {
    valid <==> generation as int == target as int + 1 && deadline > 0
}

pub open spec fn closed_target_result(
    closed: Option<TransitionPin<'_>>, recorded: Option<TransitionPin<'_>>, matches: bool,
) -> bool {
    match (closed, recorded) {
        (None, None) => matches,
        (Some(a), Some(b)) => exact_permit_result(PermitPin { transition: a, predecessor: None },
            PermitPin { transition: b, predecessor: None }, matches),
        _ => !matches,
    }
}

pub open spec fn reserve_anchor_result<P>(
    stored: Option<(P, bool)>, proposed: P, plan: ReserveAnchor<P>,
) -> bool {
    match plan {
        ReserveAnchor::Insert(value) => stored is None && proposed == value,
        ReserveAnchor::Replay(value) => stored matches Some((saved, same)) && saved == value && same,
        ReserveAnchor::Refuse => stored matches Some((_, same)) && !same,
    }
}

pub open spec fn anchor_reservation_result(
    held: AnchorReservation<'_>, observed: Option<AnchorReservation<'_>>, retained: bool,
) -> bool {
    let same_leg = observed matches Some(current)
        && held.deadline == current.deadline && held.generation == current.generation
        && held.suspended_generation == current.suspended_generation
        && held.target.operation@ == current.target.operation@
        && held.target.origin == current.target.origin
        && held.target.runtime@ == current.target.runtime@
        && held.target.target_generation == current.target.target_generation;
    &&& (retained ==> same_leg)
    &&& match observed {
        None => !retained,
        Some(current) => same_leg ==> closed_target_result(held.closed_launch, current.closed_launch, retained),
    }
}

pub open spec fn image_publication_result(rollback: bool, status: SandboxStatus, result: Option<ImagePublication>) -> bool {
    &&& (result matches Some(ImagePublication::Target) <==> !rollback && status is Active)
    &&& (result matches Some(ImagePublication::Restored) <==> rollback && status is Active)
    &&& (result matches Some(ImagePublication::Paused) <==> rollback && status is Paused)
    &&& (result is None <==> !(status is Active || rollback && status is Paused))
}

pub open spec fn image_permit_stage_result<P, E>(
    staged: Result<Confirmed<Option<P>>, E>, stage: ImagePermitStage<P, E>,
) -> bool {
    match stage {
        ImagePermitStage::Commit(value) => staged == Ok(Confirmed::Applied(Some(value))),
        ImagePermitStage::Abort(kept) => staged == kept && !(staged matches Ok(Confirmed::Applied(Some(_)))),
    }
}

pub open spec fn image_publication_scope_result(
    kind: MajorOpKind, phase: OpExecPhase, rollback: bool, allowed: bool,
) -> bool {
    allowed <==> kind is UpdateSandboxImage
        && (phase is FencingRollback && rollback || phase is Executing && !rollback)
}

pub open spec fn image_rollback_failure_result(cause: RollbackCause, failure: ImageFailure) -> bool {
    &&& (cause is Deadline ==> failure.class == "runtime_update_failed"
        && failure.detail == "the runtime image update timed out")
    &&& (!(cause is Deadline) ==> failure.class == "terminal_validation"
        && failure.detail == "the runtime image update was refused")
}

pub open spec fn image_rollback_marker_result<F>(
    phase: OpExecPhase, existing: Option<F>, marker: ImageRollbackMarker<F>,
) -> bool {
    match marker {
        ImageRollbackMarker::Keep => existing is Some && phase is FencingRollback,
        ImageRollbackMarker::Record(failure) => existing == Some(failure) && phase is Executing,
        ImageRollbackMarker::RecordCause => existing is None,
    }
}

pub open spec fn image_failure_write_result(
    target: &str, request: &str, started: bool, completed: bool, failed: bool,
    at: &str, restored: &str, write: Option<ImageFailureWrite<'_>>,
) -> bool {
    &&& (write is Some <==> started && !completed && !failed && target@ == request@)
    &&& (write matches Some(saved) ==> saved.failed_at == at && saved.observed_image == restored)
}

pub open spec fn image_terminal_replay_result(
    reason: ImageTerminalReplay, found: bool, result: Confirmed<()>,
) -> bool {
    if found {
        result is Replayed
    } else {
        match reason {
            ImageTerminalReplay::Displaced => result is StaleFence,
            ImageTerminalReplay::NoStagedRow => result is Superseded,
        }
    }
}

pub open spec fn image_terminal_stage_result<W, E>(
    staged: Result<(Confirmed<()>, Option<W>), E>, stage: ImageTerminalStage<W, E>,
) -> bool {
    match stage {
        ImageTerminalStage::Commit(write) =>
            staged matches Ok((Confirmed::Applied(_), Some(held))) && held == write,
        ImageTerminalStage::Abort(result) => match staged {
            Ok((status, write)) => result == Ok(status) && (!(status is Applied) || write is None),
            Err(error) => result == Err(error),
        },
    }
}

pub open spec fn paused_image_source_result(
    original: PublishedBinding<'_>, suspended: PublishedBinding<'_>, anchor: u64, generation: Option<u64>,
) -> bool {
    let same_boot = (original.boot is None && suspended.boot is None)
        || (original.boot matches Some(old) && suspended.boot matches Some(stopped) && old@ == stopped@);
    let original_binding = same_boot && original.generation == suspended.generation
        && original.bound_at@ == suspended.bound_at@;
    let eligible = suspended.generation is Some && original.runtime@ == suspended.runtime@
        && original.image@ == suspended.image@ && (suspended.generation == Some(anchor) || original_binding);
    &&& (generation is Some <==> eligible)
    &&& (generation is Some ==> generation == suspended.generation)
}

pub open spec fn image_terminal_parent_result(
    current: ImageTerminalParent<'_>, next: ImageTerminalParent<'_>, same_home: bool,
    receipt_valid: bool, valid: bool,
) -> bool {
    valid <==> (receipt_valid && same_home && current.sandbox@ == next.sandbox@
        && current.owner@ == next.owner@ && next.revision as int == current.revision as int + 1)
}

pub open spec fn image_terminal_write_result(
    leg: ImageTerminalLeg<'_>, retained: Option<PublishedBinding<'_>>, high_water: u64,
    followup: bool, write: Option<ImageTerminalWrite<'_>>,
) -> bool {
    let eligible = !followup && match leg {
        ImageTerminalLeg::Target { generation, .. } | ImageTerminalLeg::Restored { generation, .. } =>
            generation == high_water,
        ImageTerminalLeg::Paused { generation, original, runtime, dispatch_present, running, .. } =>
            generation == high_water && !dispatch_present && !running
                && (retained matches Some(binding) && binding.runtime@ == runtime@ && binding.image@ == original@),
    };
    &&& (write is Some <==> eligible)
    &&& (write matches Some(saved) && saved.generation == high_water || write is None)
    &&& match write {
        None => !eligible,
        Some(saved) => match leg {
            ImageTerminalLeg::Target { image, .. } =>
                saved.image == image && saved.rollback_deadline is None && saved.anchor_deadline is None,
            ImageTerminalLeg::Restored { original, deadline, .. } =>
                saved.image == original && saved.rollback_deadline == Some(deadline) && saved.anchor_deadline == Some(deadline),
            ImageTerminalLeg::Paused { original, deadline, .. } =>
                saved.image == original && saved.rollback_deadline == Some(deadline) && saved.anchor_deadline is None,
        },
    }
}

pub open spec fn active_image_binding_result(
    image: &str, generation: u64, dispatch: ReopenBinding<'_>, binding: Option<PublishedBinding<'_>>,
    accepted: bool,
) -> bool {
    accepted <==> (binding matches Some(runtime)
        && runtime.image@ == image@ && runtime.runtime@ == dispatch.runtime@
        && runtime.generation == Some(dispatch.generation) && dispatch.generation == generation
        && (runtime.boot matches Some(boot) && boot@ == dispatch.boot@))
}

pub open spec fn original_provider_result(
    operation: &str, original: PublishedBinding<'_>, recovery: Option<OriginalProvider<'_>>,
    generation: Option<u64>,
) -> bool {
    let held = recovery matches Some(state) && (state.suspended matches Some(binding)
        && state.validated && state.operation@ == operation@
        && binding.runtime@ == original.runtime@ && binding.image@ == original.image@
        && binding.bound_at@ == original.bound_at@ && binding.generation == original.generation
        && ((binding.boot is None && original.boot is None)
            || (binding.boot matches Some(a) && original.boot matches Some(b) && a@ == b@)));
    &&& (recovery is None ==> generation == original.generation)
    &&& (recovery is Some ==> (generation is Some <==> held))
    &&& (generation is Some && recovery is Some ==> (recovery matches Some(state)
        && generation == Some(state.provider_generation)))
}

pub open spec fn permit_validation_result<E>(
    authority: PermitAuthority<'_>, generation: Result<u64, E>, permit: Option<PermitPin<'_>>,
    conflict: E, result: Result<PermitValidation<'_>, E>,
) -> bool {
    match (generation, authority.uid, permit) {
        (Err(error), _, _) => result == Err(error),
        (Ok(_), None, _) => result == Err(conflict),
        (Ok(_), Some(_), None) => result matches Ok(PermitValidation::Ready),
        (Ok(generation), Some(uid), Some(pin)) => {
            let expected = TransitionBinding {
                operation: authority.operation, runtime: authority.runtime,
                generation, action: authority.action, uid,
            };
            let valid = permit_transition_result(expected, pin.transition, pin.predecessor, Ok(pin.predecessor));
            let refused = permit_transition_result(expected, pin.transition, pin.predecessor, Err(()));
            (refused && result == Err(conflict)) || (valid && match pin.predecessor {
                None => result matches Ok(PermitValidation::Ready),
                Some(source) => result matches Ok(PermitValidation::ReadHome { transition, source: observed })
                    && transition == pin.transition && observed == source,
            })
        },
    }
}

pub open spec fn memory_image_binding_result(
    evidence: MemoryImageEvidence<'_>, binding: PublishedBinding<'_>,
    attached: Option<PublishedBinding<'_>>, plan: MemoryImageWrite,
) -> bool {
    let eligible = !evidence.resume_pause && !evidence.needs_credential && evidence.quiescent
        && !evidence.unpublished && evidence.valid_binding && evidence.rollback_image is Some
        && binding.image@ == evidence.target@ && binding.boot is Some
        && (binding.generation matches Some(generation) && generation > evidence.source_generation);
    let retained = attached matches Some(existing) && existing.runtime@ == binding.runtime@
        && existing.generation == binding.generation
        && (existing.boot matches Some(boot) && binding.boot matches Some(next) && boot@ == next@)
        && existing.image@ == binding.image@ && existing.bound_at@ == binding.bound_at@;
    let next = !retained && !evidence.retained_transition && !evidence.provisioning
        && (binding.generation matches Some(gen) && gen as int == evidence.high_water as int + 1)
        && (evidence.original matches Some(original) && evidence.rollback_image matches Some(rollback)
            && original@ == rollback@)
        && binding.bound_at@ == evidence.at@;
    &&& (plan is Retain <==> eligible && retained && binding.generation == Some(evidence.high_water))
    &&& (plan is Bind <==> eligible && next)
    &&& (plan matches MemoryImageWrite::Bind(generation) ==> binding.generation == Some(generation))
    &&& (plan is Refuse <==> !eligible || !(next || (retained && binding.generation == Some(evidence.high_water))))
}

pub open spec fn memory_image_publication_result(
    plan: &MemoryImageWrite, read: MemoryImageRead, step: MemoryImageStep,
) -> bool {
    let can_complete = plan is Retain && read is Pending
        || plan is Bind && (read matches MemoryImageRead::Validated(valid) && valid);
    let exact = !(plan is Refuse) && (read matches MemoryImageRead::Finished { completed, exact }
        && completed && exact);
    match step {
        MemoryImageStep::Bind(generation) => *plan == MemoryImageWrite::Bind(generation) && read is Pending,
        MemoryImageStep::Complete => can_complete,
        MemoryImageStep::Accept => exact,
        MemoryImageStep::Refuse => !can_complete && !exact && !(plan is Bind && read is Pending),
    }
}

pub open spec fn dispatch_boot_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}

pub open spec fn dispatch_receiver_result(
    expected: DispatchIdentity<'_>, observed: DispatchIdentity<'_>,
    original_boot: Option<&str>, boot: &str, digest_valid: bool, valid: bool,
) -> bool {
    let bytes = boot.spec_bytes();
    valid <==> digest_valid
        && observed.runtime@ == expected.runtime@ && observed.sandbox@ == expected.sandbox@
        && observed.generation == expected.generation && observed.home@ == expected.home@
        && !(original_boot matches Some(previous) && previous@ == boot@)
        && bytes.len() == 32
        && (forall |i: int| 0 <= i < bytes.len() ==> dispatch_boot_byte(#[trigger] bytes[i]))
}

pub open spec fn dispatch_predecessor_result(
    phase: OpExecPhase, current: bool, boot: &str, previous: Option<Option<(bool, &str)>>,
    check: DispatchCheck,
) -> bool {
    let rollback = phase is FencingRollback;
    let unsafe_prior = previous matches Some(Some((valid, prior))) && (!valid || prior@ == boot@);
    &&& (check is ReadTarget <==> current && rollback && previous is None)
    &&& (check is Refuse <==> !current || rollback && unsafe_prior)
    &&& (check is Accept <==> current && (!rollback || previous is Some && !unsafe_prior))
}

pub open spec fn dispatch_write_result<P>(
    proposed: &P, observed: Option<bool>, plan: DispatchWrite<'_, P>,
) -> bool {
    match plan {
        DispatchWrite::Insert(batch) => observed is None && batch == proposed,
        DispatchWrite::CheckDeadline => observed matches Some(same) && same,
        DispatchWrite::Superseded => observed matches Some(same) && !same,
    }
}

pub open spec fn dispatch_replay_result<E>(read: Result<bool, E>, result: Result<Confirmed<()>, E>) -> bool {
    match read {
        Ok(live) => (live && result == Ok(Confirmed::Replayed(())))
            || (!live && result == Ok(Confirmed::Superseded)),
        Err(error) => result == Err(error),
    }
}

pub open spec fn unlaunched_image_source_result(
    phase: OpExecPhase, evidence: UnlaunchedEvidence, allowed: bool,
) -> bool {
    !allowed <==> phase is FencingRollback && !evidence.closed_launch
        && (evidence.target_launch || evidence.target_dispatch)
}

pub open spec fn image_participant_row_result<T, E>(
    count: usize, maximum: usize, read: Result<T, E>, row: Option<Result<T, E>>,
) -> bool {
    &&& (row is None <==> count == maximum)
    &&& (row is Some ==> row == Some(read))
}

pub open spec fn image_participant_result(
    owner: &str, sandbox: &str, agent: ImageParticipant<'_>, valid: bool,
) -> bool {
    valid <==> agent.status is Paused && agent.owner@ == owner@ && agent.sandbox@ == sandbox@
        && !agent.active_turn && !agent.turn_timeout
}

pub open spec fn image_worktree_result(
    status: WorktreeStatus, assigned: Option<&str>, agent: &str, valid: bool,
) -> bool {
    valid <==> status is Ready && (assigned matches Some(id) && id@ == agent@)
}

pub open spec fn image_publication_material_result(
    current: ImagePublicationCredential, read: ImageCredentialRead, step: ImageCredentialStep,
) -> bool {
    let material = current.identity_matches;
    let source = read matches ImageCredentialRead::Source(verified) && verified;
    let connection = read matches ImageCredentialRead::Connection(verified) && verified
        && current.unchanged && current.current && !current.pending;
    match step {
        ImageCredentialStep::CheckSource => material && read is Pending,
        ImageCredentialStep::CheckConnection => material && source,
        ImageCredentialStep::Publish => material && connection,
        ImageCredentialStep::Refuse => !material || !(read is Pending || source || connection),
    }
}

pub open spec fn image_publication_roster_result(
    count: usize, changes: usize, tombstones_match: bool, valid: bool,
) -> bool {
    valid <==> changes == count && tombstones_match
}

pub open spec fn image_child_write_result(
    status: AgentStatus, attached: bool, format: Option<bool>, step: ImageChildWrite,
) -> bool {
    let present = attached <==> status is Ready;
    match step {
        ImageChildWrite::Refuse => !present,
        ImageChildWrite::ReadFormat => present && format is None,
        ImageChildWrite::Retained => present && (format matches Some(scoped) && scoped),
        ImageChildWrite::Legacy => present && (format matches Some(scoped) && !scoped),
    }
}

pub open spec fn image_attachment_result(
    target: ImageAttachmentTarget<'_>, agent: ImageAttachmentAgent<'_>, attachment: ImageAttachmentProof<'_>,
    result: Option<u64>,
) -> bool {
    let generation = agent.previous matches Some(previous) && previous > 0 && previous < u64::MAX
        && (agent.generation matches Some(next) && next >= target.generation
            && next > previous && (next == target.generation || next as int == previous as int + 1));
    let authority = agent.kind is UpdateSandboxImage && agent.operation@ == target.operation@
        && agent.status is Ready && agent.owner@ == target.owner@ && agent.sandbox@ == target.sandbox@;
    let receipt = attachment.slot@ == target.slot@ && attachment.runtime@ == target.runtime@
        && (target.boot matches Some(boot) && boot@ == attachment.boot@)
        && attachment.fence == target.fence && attachment.operation@.len() > 0
        && (agent.conversation matches Some(id) && id@ == attachment.conversation@);
    &&& (result is Some <==> generation && authority && receipt)
    &&& (result is Some ==> result == agent.generation)
}

pub open spec fn dispatch_phase_result(phase: OpExecPhase, fields: RollbackFields, allowed: bool) -> bool {
    let progressed = fields.cause || fields.reservation || fields.dispatch || fields.source_stop
        || fields.target_stop || fields.anchor_launch || fields.anchor_stop;
    !allowed <==> phase is Executing && progressed
}

pub open spec fn image_boot_ready_result(
    install_ready: bool, restore_pending: bool, original_boot: Option<&str>, boot: &str, ready: bool,
) -> bool {
    !ready <==> (!install_ready || restore_pending || (original_boot matches Some(previous) && previous@ == boot@))
}

pub open spec fn image_credential_result(managed: bool, expires: Option<u64>, deadline: i64, allowed: bool) -> bool {
    allowed <==> !managed || (expires matches Some(end) && deadline >= 0 && (deadline as int) < end as int * 1_000)
}

pub open spec fn image_marker_target_result(
    admitted: Option<&str>, stored: Option<&str>, step: ImageMarkerTarget,
) -> bool {
    match step {
        ImageMarkerTarget::Skip => admitted is None,
        ImageMarkerTarget::Read => admitted is Some && stored is None,
        ImageMarkerTarget::Matched => admitted matches Some(request)
            && (stored matches Some(target) && request@ == target@),
        ImageMarkerTarget::Disagrees => admitted matches Some(request)
            && (stored matches Some(target) && request@ != target@),
    }
}

pub open spec fn image_marker_clock_result(sample: &str, stored: &str, selected: &str) -> bool {
    let past = stored.spec_bytes();
    let now = sample.spec_bytes();
    (selected == sample && cma_types::content_digest::order::lex_less(past, now))
        || (selected == stored && (past == now || cma_types::content_digest::order::lex_less(now, past)))
}

pub open spec fn image_anchor_read_result(
    leg: &Option<ImageLeg>, read: ImageAnchorRead, step: ImageAnchorStep,
) -> bool {
    let anchor = *leg matches Some(ImageLeg::Anchor);
    match step {
        ImageAnchorStep::Conflict => !anchor,
        ImageAnchorStep::ReadTarget => anchor && read is Scope,
        ImageAnchorStep::Corrupt => anchor && read matches ImageAnchorRead::Original(None),
        ImageAnchorStep::ReadSandbox => anchor && read matches ImageAnchorRead::Original(Some(_)),
    }
}

pub open spec fn image_anchor_replay_result(
    stored: AnchorReservation<'_>, proposed: AnchorReservation<'_>, same: bool,
) -> bool {
    let identity = stored.target.operation@ == proposed.target.operation@
        && stored.target.origin == proposed.target.origin
        && stored.target.runtime@ == proposed.target.runtime@
        && stored.target.target_generation == proposed.target.target_generation
        && stored.suspended_generation == proposed.suspended_generation;
    &&& (same ==> identity)
    &&& (identity ==> closed_target_result(stored.closed_launch, proposed.closed_launch, same))
}

pub open spec fn image_directory_equal(left: ImageDirectory<'_>, right: ImageDirectory<'_>) -> bool {
    left.home@ == right.home@ && left.incarnation@ == right.incarnation@ && left.path@ == right.path@
}

pub open spec fn image_directories_result(
    acknowledged: &[ImageDirectory<'_>], dispatched: &[ImageDirectory<'_>], same: bool,
) -> bool {
    same <==> acknowledged.len() == dispatched.len()
        && (forall|i: int| 0 <= i < acknowledged.len() ==>
            image_directory_equal(#[trigger] acknowledged[i], #[trigger] dispatched[i]))
}

pub open spec fn image_directory_source_result<P, E>(
    stored: Result<Option<P>, E>, step: Result<ImageDirectorySource<P>, E>,
) -> bool {
    match step {
        Ok(ImageDirectorySource::Replay(list)) => stored == Ok(Some(list)),
        Ok(ImageDirectorySource::ReadPending) => stored == Ok(None),
        Err(error) => stored == Err(error),
    }
}

pub open spec fn image_dispatch_match_result(
    stored: ImageDispatch<'_>, used: Option<ImageDispatch<'_>>, directories_match: bool, same: bool,
) -> bool {
    same <==> (used matches Some(used)
        && stored.runtime@ == used.runtime@
        && stored.sandbox@ == used.sandbox@
        && stored.generation == used.generation
        && stored.home@ == used.home@
        && stored.boot@ == used.boot@
        && stored.digest@ == used.digest@
        && directories_match)
}

pub open spec fn image_replay_leg_result(rollback: bool, leg: ImageReplayLeg) -> bool {
    if rollback {
        leg.phase@ == "fencing_rollback"@ && leg.dispatch@ == "op_image_update_anchor_dispatch"@
    } else {
        leg.phase@ == "executing"@ && leg.dispatch@ == "op_image_update_target_dispatch"@
    }
}

pub open spec fn image_replay_proof_result<P>(observed: Option<(P, bool)>, selected: Result<Option<P>, ()>) -> bool {
    match selected {
        Ok(None) => observed is None,
        Ok(Some(saved)) => observed matches Some((held, exact)) && exact && held == saved,
        Err(_) => observed matches Some((_, exact)) && !exact,
    }
}

#[verifier::prophetic]
pub open spec fn image_memory_parent_one_answer<'a, T, F: FnOnce(&'a T, &'a T) -> bool>(
    completed: bool, expected: &'a T, proposed: &'a T, equal: F,
) -> bool {
    let pair = (expected, proposed);
    completed ==> equal.requires(pair)
        && (forall|one: bool, other: bool|
            #[trigger] equal.ensures(pair, one) && #[trigger] equal.ensures(pair, other) ==> one == other)
}

#[verifier::prophetic]
pub open spec fn image_memory_parent_result<'a, T, F: FnOnce(&'a T, &'a T) -> bool>(
    completed: bool, expected: &'a T, proposed: &'a T, equal: F, accepted: bool,
) -> bool {
    (accepted ==> completed)
        && (completed ==> equal.ensures((expected, proposed), accepted))
}

pub open spec fn image_required_dispatch_result<P>(
    stored: Option<(P, bool)>, selected: Result<P, ()>,
) -> bool {
    match selected {
        Ok(dispatch) => stored matches Some((held, exact)) && exact && held == dispatch,
        Err(_) => stored is None || (stored matches Some((_, exact)) && !exact),
    }
}

pub open spec fn image_replay_guard_result<P>(field: ImageReplayField<P>, guard: ImageReplayGuard<P>) -> bool {
    match guard {
        ImageReplayGuard::WholeValue => field matches ImageReplayField::Value(None),
        ImageReplayGuard::IntegerAndValue => field matches ImageReplayField::Value(Some(_)),
        ImageReplayGuard::Successor => field matches ImageReplayField::Pause(None),
        ImageReplayGuard::ExactPause(pause) => field matches ImageReplayField::Pause(Some(held)) && held == pause,
    }
}

pub open spec fn image_grant_equal(left: ImageServiceGrant<'_>, right: ImageServiceGrant<'_>) -> bool {
    left.authorized_by@ == right.authorized_by@
        && left.authorized_at@ == right.authorized_at@
        && left.floor == right.floor
        && left.services.len() == right.services.len()
        && (forall|i: int| 0 <= i < left.services.len() ==>
            (#[trigger] left.services[i])@ == (#[trigger] right.services[i])@)
}

pub open spec fn image_scope_equal(left: ImageServiceScope<'_>, right: ImageServiceScope<'_>) -> bool {
    let connection = match (left.connection, right.connection) {
        (Some((service, id)), Some((other, other_id))) => service@ == other@ && id@ == other_id@,
        _ => left.connection is None && right.connection is None,
    };
    connection && left.revision == right.revision
        && left.authorized_by@ == right.authorized_by@
        && left.authorized_at@ == right.authorized_at@
        && left.floor == right.floor
        && cma_sandbox_domain::runtime_binding::exact_runtime_binding_fields(left.runtime)
            == cma_sandbox_domain::runtime_binding::exact_runtime_binding_fields(right.runtime)
        && left.services.len() == right.services.len()
        && (forall|i: int| 0 <= i < left.services.len() ==>
            (#[trigger] left.services[i])@ == (#[trigger] right.services[i])@)
        && left.runtime_services.len() == right.runtime_services.len()
        && (forall|i: int| 0 <= i < left.runtime_services.len() ==>
            (#[trigger] left.runtime_services[i])@ == (#[trigger] right.runtime_services[i])@)
}

pub open spec fn image_credential_ledger_result(
    before: ImageCredentialLedger<'_>, after: ImageCredentialLedger<'_>,
    identity: ImageCredentialIdentity, same: bool,
) -> bool {
    let scope = match (before.scope, after.scope) {
        (Some(left), Some(right)) => image_scope_equal(left, right),
        _ => before.scope is None && after.scope is None,
    };
    same <==> identity.source && identity.current && identity.pending
        && before.key_generation == after.key_generation
        && before.delivered == after.delivered
        && before.sign_in == after.sign_in
        && before.reaches.len() == after.reaches.len()
        && (forall|i: int| 0 <= i < before.reaches.len() ==>
            (#[trigger] before.reaches[i])@ == (#[trigger] after.reaches[i])@)
        && scope
        && before.grants.len() == after.grants.len()
        && (forall|i: int| 0 <= i < before.grants.len() ==>
            image_grant_equal(#[trigger] before.grants[i], #[trigger] after.grants[i]))
        && before.revoke_debt.len() == after.revoke_debt.len()
        && (forall|i: int| 0 <= i < before.revoke_debt.len() ==>
            (#[trigger] before.revoke_debt[i]).0@ == (#[trigger] after.revoke_debt[i]).0@
            && before.revoke_debt[i].1@ == after.revoke_debt[i].1@)
}

pub open spec fn image_failure_origin_result(origin: ImageFailureOrigin, failure: ImageEffectFailure) -> bool {
    match failure {
        ImageEffectFailure::StaleFence => origin is AdapterStaleFence,
        ImageEffectFailure::Conflict => origin is StoreConflict,
        ImageEffectFailure::NotFound => origin is StoreNotFound,
        ImageEffectFailure::Unavailable => origin is AdapterUnavailable || origin is StoreUnavailable,
        ImageEffectFailure::Refused => !(origin is AdapterStaleFence || origin is StoreConflict
            || origin is StoreNotFound || origin is AdapterUnavailable || origin is StoreUnavailable),
    }
}

pub open spec fn image_name_byte(name: Seq<u8>, index: int) -> bool {
    let byte = name[index];
    (b'0' <= byte <= b'9' || b'a' <= byte <= b'z' || b'A' <= byte <= b'Z')
        || (index > 0 && index + 1 < name.len()
            && (byte == b'.' || byte == b'_' || byte == b'-' || byte == b'/' || byte == b':')
            && !(byte == b'/' && name[index-1] == b'/'))
}

pub open spec fn image_immutable_target_result(parts: Option<(&[u8], bool)>, valid: bool) -> bool {
    valid <==> (parts matches Some((name, digest)) && digest && 0 < name.len() <= 2_048
        && (forall|i: int| 0 <= i < name.len() ==> #[trigger] image_name_byte(name@, i)))
}

pub open spec fn image_recovery_guard_result(
    qualified: bool, sandbox: &str, fence: u64, guard: Option<ImageRecoveryGuard<'_>>,
) -> bool {
    match guard {
        None => !qualified,
        Some(write) => qualified && write.sandbox@ == sandbox@ && write.fence == fence
            && write.phase is Executing && write.status@ == "rotating"@
            && write.comparison@ == "$lt"@ && write.clock@ == "$$NOW"@
            && write.deadline@ == "$op_lease.deadline_at_ms"@,
    }
}

pub open spec fn image_terminal_failure_result<F>(
    existing: Option<F>, cause: RollbackCause, selected: ImageTerminalFailure<F>,
) -> bool {
    match selected {
        ImageTerminalFailure::Retain(saved) => existing == Some(saved),
        ImageTerminalFailure::Record(reason) => existing is None && cause == reason,
    }
}

pub open spec fn image_recorded_rollback_result<E>(field: Result<&str, E>, image: Option<&str>) -> bool {
    match image {
        Some(saved) => field matches Ok(observed) && saved@ == observed@,
        None => field is Err,
    }
}

pub open spec fn image_park_failure_result(
    target: Option<&str>, current: Option<&cma_sandbox_domain::lease::ActiveOpLease>,
    expected: &cma_sandbox_domain::lease::ActiveOpLease, recorded: bool, time_valid: bool,
    allowed: bool,
) -> bool {
    allowed <==> target is Some && (current matches Some(held)
        && cma_sandbox_domain::lease::lease_facts(held) == cma_sandbox_domain::lease::lease_facts(expected))
        && !(cma_sandbox_domain::lease::lease_facts(expected).7 is FencingRollback && recorded) && time_valid
}

pub open spec fn image_home_claim_result(
    expected: bool, authority: bool, pool: bool, matched: Option<bool>, accepted: bool,
) -> bool {
    accepted <==> (!expected && !authority && !pool)
        || (expected && authority && (matched matches Some(same) && same))
}

pub open spec fn image_home_identity_result<H, E>(read: Result<H, E>, home: Option<H>) -> bool {
    match home {
        Some(identity) => read == Ok(identity),
        None => read is Err,
    }
}

pub open spec fn image_provider_generation_result(
    observed: Option<u64>,
    reserved: Option<u64>,
    source: u64,
    generation: u64,
) -> bool {
    (observed matches Some(actual) && actual == generation)
        || (observed is None && (reserved matches Some(held) && held == generation))
        || (observed is None && reserved is None && generation == source)
}

pub open spec fn image_recovery_floor_result(
    generation: u64,
    source: u64,
    high_water: u64,
    quiesced: bool,
    boot: bool,
    absent: bool,
    conversations: usize,
    allowed: bool,
) -> bool {
    allowed <==> !boot && absent && conversations == 0 && source < generation
        && generation <= high_water && (quiesced || generation == high_water)
}

pub open spec fn image_recovery_predecessor_result(
    reserved: Option<&str>,
    predecessor: Option<&cma_sandbox_domain::lease::ActiveOpLease>,
    operation: Option<&cma_sandbox_domain::lease::ActiveOpLease>,
    allowed: bool,
) -> bool {
    allowed <==> (reserved is None && predecessor is None)
        || (reserved matches Some(id) && predecessor matches Some(old) && operation matches Some(current)
            && cma_sandbox_domain::lease::lease_facts(current).1 is UpdateSandboxImage
            && cma_sandbox_domain::lease::lease_facts(old).1 is ReviveSandbox
            && cma_sandbox_domain::lease::lease_facts(old).7 is Executing
            && cma_sandbox_domain::lease::lease_facts(old).0 == id@
            && cma_sandbox_domain::lease::lease_facts(old).0 != cma_sandbox_domain::lease::lease_facts(current).0
            && !cma_sandbox_domain::lease::lease_origin_rule(old, 0)
            && cma_sandbox_domain::lease::lease_facts(old).2 < u64::MAX
            && cma_sandbox_domain::lease::lease_origin_rule(current,
                (cma_sandbox_domain::lease::lease_facts(old).2 + 1) as u64))
}

pub open spec fn image_plan_size_result(
    fields: Option<usize>,
    encoded: Option<usize>,
    allowed: bool,
) -> bool {
    allowed <==> (fields matches Some(count) && count > 0)
        && (encoded is None || (encoded matches Some(bytes) && bytes <= 65_536))
}

pub open spec fn image_plan_digest_result(
    required: bool,
    expected: &str,
    digest: Option<&str>,
    allowed: bool,
) -> bool {
    allowed <==> required && (digest matches Some(observed) && observed@ == expected@)
}

pub open spec fn image_recovery_identity_result(
    recorded: ImageRecoveryIdentity<'_>, current: ImageRecoveryIdentity<'_>, same: bool,
) -> bool {
    same <==> recorded.sandbox@ == current.sandbox@ && recorded.owner@ == current.owner@
        && recorded.profile@ == current.profile@ && recorded.revision == current.revision
        && recorded.digest@ == current.digest@
}

pub open spec fn image_history_set_result(
    expected: &[(&str, &str)],
    observed: &[(&str, &str)],
    submitted: usize,
    allowed: bool,
) -> bool {
    allowed <==> observed.len() == submitted && expected.len() == observed.len()
        && (forall |i: int| 0 <= i < expected.len() ==>
            (#[trigger] expected[i]).0@ == (#[trigger] observed[i]).0@
            && expected[i].1@ == observed[i].1@)
}

pub open spec fn image_recovery_receipt_result(
    admitted: ImageRecoveryPin<'_>, receipt: ImageRecoveryPin<'_>, absent: bool,
    completed: Option<u64>, valid: bool,
) -> bool {
    valid <==> admitted.operation@ == receipt.operation@ && admitted.runtime@ == receipt.runtime@
        && admitted.generation == receipt.generation && admitted.home@ == receipt.home@
        && ((admitted.boot is None && receipt.boot is None)
            || (admitted.boot matches Some(a) && receipt.boot matches Some(b) && a@ == b@))
        && admitted.digest@ == receipt.digest@ && absent && completed is Some
}

pub open spec fn image_unpublished_binding_result(
    pin: ImageRecoveryPin<'_>, operation: &str, source_generation: u64, home: &str,
    absent: bool, count: usize, suspended: Option<PublishedBinding<'_>>, valid: bool,
) -> bool {
    valid <==> pin.operation@ == operation@ && pin.generation == source_generation
        && pin.home@ == home@ && (pin.boot is Some || (absent && count == 0))
        && (suspended is None || (suspended matches Some(binding)
            && binding.runtime@ == pin.runtime@ && binding.generation == Some(pin.generation)
            && (pin.boot is None || binding.boot is None
                || (pin.boot matches Some(boot) && binding.boot matches Some(held) && held@ == boot@))))
}

pub open spec fn image_recovery_progress_result(
    admitted: u64,
    receipt: Option<Option<u64>>,
    current: bool,
    suspended: bool,
    provision: bool,
    floor: u64,
    generation: u64,
    booted: bool,
    allowed: bool,
) -> bool {
    allowed <==> (receipt matches Some(Some(at)) && at >= admitted)
        || (receipt is None && !current && suspended && !provision
            && (floor == generation || (!booted && floor > generation)))
}

pub open spec fn image_request_settled_result(
    status: SandboxStatus,
    active: bool,
    legacy: bool,
    request: Option<(bool, bool, bool, bool)>,
    settled: bool,
) -> bool {
    settled <==> (request is None || (request matches Some((terminal, started, failure, transition))
        && (terminal || (legacy && (status is Active || status is Paused)
            && !active && started && failure && !transition))))
}

pub open spec fn image_admitted_target_result(
    status: SandboxStatus,
    active: bool,
    request: Option<(&str, bool)>,
    target: Option<&str>,
) -> bool {
    let eligible = active && status is Rotating && (request matches Some((_, started)) && started);
    match target {
        Some(result) => eligible && (request matches Some((image, _)) && result@ == image@),
        None => !eligible,
    }
}

pub open spec fn image_resumed_binding_result(
    previous: Option<PublishedBinding<'_>>, target: Option<&str>, next: PublishedBinding<'_>, valid: bool,
) -> bool {
    valid <==> previous is None || (previous matches Some(old)
        && old.runtime@ == next.runtime@
        && ((target matches Some(image) && next.image@ == image@)
            || (target is None && next.image@ == old.image@))
        && (next.generation matches Some(new) && (old.generation is None
            || (old.generation matches Some(prior) && new > prior)))
        && (next.boot matches Some(boot) && (old.boot is None
            || (old.boot matches Some(prior) && prior@ != boot@))))
}

pub open spec fn image_publication_target_result<P>(
    request: Option<(&str, P)>, installed: Option<&str>, step: Result<Option<P>, ()>,
) -> bool {
    match step {
        Ok(None) => request is None,
        Ok(Some(pending)) => request matches Some((target, original)) && pending == original
            && (installed matches Some(binding) && binding@ == target@),
        Err(_) => request matches Some((target, _))
            && !(installed matches Some(binding) && binding@ == target@),
    }
}

pub open spec fn image_publication_policy_result(
    transition: Option<(bool, u64)>,
    observed: Option<(bool, u64, &str)>,
    boot: Option<&str>,
    valid: bool,
) -> bool {
    valid <==> transition is None || (transition matches Some((journal, generation))
        && observed matches Some((actual, successor, expected)) && boot matches Some(bound)
        && journal == actual && generation == successor && bound@ == expected@)
}

pub open spec fn image_memory_source_result<T, H, B>(
    target: Option<T>, home: Option<H>, binding: Option<B>, source: Option<(T, H, B)>,
) -> bool {
    match source {
        Some((image, original, next)) => target == Some(image) && home == Some(original) && binding == Some(next),
        None => target is None || home is None || binding is None,
    }
}

pub open spec fn image_quiescence_write_result(
    lease: &cma_sandbox_domain::lease::ActiveOpLease, holder: &str, fence: u64, operation: &str,
    now: u64, updated: Option<u64>, completed: Option<u64>, running: bool, suspended: bool,
    provisioning: bool, valid: bool,
) -> bool {
    let held = cma_sandbox_domain::lease::lease_facts(lease);
    valid <==> held.1 is UpdateSandboxImage && held.7 is Executing
        && held.4 == holder@ && held.2 == fence && held.0 == operation@
        && (now as int) * 1000 < held.5 && (now as int) * 1000 < held.6
        && !running && suspended && !provisioning
        && (updated matches Some(at) && at <= now)
        && (completed matches Some(at) && at <= now)
}

pub open spec fn image_quiescence_replay_result(exact: Option<bool>, valid: bool) -> bool {
    valid <==> exact is None || (exact matches Some(same) && same)
}

pub open spec fn image_recovery_retryable_result(origin: ImageFailureOrigin, transient: bool) -> bool {
    transient <==> origin is AdapterNativeClaimNotReady || origin is AdapterRuntimeStartupHold
        || origin is AdapterUnavailable || origin is AdapterRuntimeCapacity
        || origin is AdapterTransactionCleanupCapacityExhausted || origin is AdapterAtCapacity
        || origin is AdapterInputAuthorityUnavailable || origin is AdapterPromptNotWritten
        || origin is AdapterRuntimeLedgerHold
}

pub open spec fn image_recovery_schedule_result(
    origin: ImageFailureOrigin, attempts: u32, base: u128, schedule: ImageRecoverySchedule,
) -> bool {
    let exceeded = if origin is StoreCorrupt { attempts >= 3 } else { attempts >= 12 };
    let scale = if attempts == 0 { 1int } else if attempts == 1 { 2int }
        else if attempts == 2 { 4int } else if attempts == 3 { 8int } else { 16int };
    let scaled = (base as int) * scale;
    match schedule {
        ImageRecoverySchedule::CustodyLost => origin is StoreConflict,
        ImageRecoverySchedule::Hold => !(origin is StoreConflict) && exceeded,
        ImageRecoverySchedule::Retry(delay) => !(origin is StoreConflict) && !exceeded
            && (delay as int) == if base >= 300_000_000_000 { base as int }
                else if scaled <= 300_000_000_000 { scaled } else { 300_000_000_000int },
    }
}

pub open spec fn image_quiescence_claim_result(
    resource: bool, parent: &str, sandbox: &str,
    expected: &cma_sandbox_domain::lease::ActiveOpLease,
    current: Option<&cma_sandbox_domain::lease::ActiveOpLease>, valid: bool,
) -> bool {
    valid <==> resource && parent@ == sandbox@ && cma_sandbox_domain::lease::lease_facts(expected).1 is UpdateSandboxImage
        && cma_sandbox_domain::lease::lease_facts(expected).7 is Executing && (current matches Some(held)
            && cma_sandbox_domain::lease::lease_facts(held) == cma_sandbox_domain::lease::lease_facts(expected))
}

pub open spec fn image_quiescence_source_result<R>(operation: &str, observed: Option<(&str, R)>, selected: Option<R>) -> bool {
    match selected {
        Some(saved) => observed matches Some((id, original)) && id@ == operation@ && original == saved,
        None => !(observed matches Some((id, _)) && id@ == operation@),
    }
}

pub open spec fn image_request_terminal_result(completed: bool, failed: bool, terminal: bool) -> bool {
    terminal <==> completed || failed
}

pub open spec fn image_native_source_result(
    parent: &str, sandbox: &str, binding: PublishedBinding<'_>, requested: ReopenBinding<'_>,
    valid: bool,
) -> bool {
    valid <==> binding.runtime@ == requested.runtime@ && binding.generation == Some(requested.generation)
        && (binding.boot matches Some(boot) && boot@ == requested.boot@) && parent@ == sandbox@
}

pub open spec fn image_native_inspection_result<S>(
    runtime: &str, sandbox: &str, generation: u64,
    observed: Option<(&str, &str, u64, bool, Option<S>)>, selected: Option<S>,
) -> bool {
    let eligible = observed matches Some((handle, parent, actual, running, _))
        && handle@ == runtime@ && parent@ == sandbox@ && actual == generation && running;
    match selected {
        Some(status) => eligible && (observed matches Some((_, _, _, _, Some(held))) && held == status),
        None => !eligible || observed matches Some((_, _, _, _, None)),
    }
}

pub open spec fn image_native_status_result(expected: &str, boot: &str, pending: bool, next: ImageNativeStatus) -> bool {
    match next {
        ImageNativeStatus::WrongBoot => expected@ != boot@,
        ImageNativeStatus::Restoring => expected@ == boot@ && pending,
        ImageNativeStatus::VerifyHome => expected@ == boot@ && !pending,
    }
}

pub open spec fn image_quiescence_path_result<T>(
    recorded: bool, current: Option<bool>, boot: Option<T>, path: ImageQuiescencePath<T>,
) -> bool {
    let ready = !recorded && (current matches Some(same) && same);
    match path {
        ImageQuiescencePath::Refuse => recorded || (current matches Some(same) && !same),
        ImageQuiescencePath::ReadParent => !recorded && current is None,
        ImageQuiescencePath::Nonexecuting => ready && boot is None,
        ImageQuiescencePath::Booted(process) => ready && boot == Some(process),
    }
}

pub open spec fn image_nonexecuting_verification_result(
    booted: bool, absent: bool, count: usize, agents: Option<usize>, parent: Option<bool>,
    step: ImageNonexecutingStep,
) -> bool {
    let empty = !booted && absent && count == 0;
    match step {
        ImageNonexecutingStep::Refuse => !empty || (agents matches Some(n) && n != 0)
            || (agents == Some(0) && (parent matches Some(same) && !same)),
        ImageNonexecutingStep::ReadAgents => empty && agents is None,
        ImageNonexecutingStep::ReadParent => empty && agents == Some(0) && parent is None,
        ImageNonexecutingStep::Verify => empty && agents == Some(0) && (parent matches Some(same) && same),
    }
}
}
