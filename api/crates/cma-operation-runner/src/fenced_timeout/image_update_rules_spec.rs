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
    match result {
        Ok(pin) => observed == Confirmed::Applied(pin) || observed == Confirmed::Replayed(pin),
        Err(()) => observed is Superseded || observed is StaleFence,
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
    &&& (result is Err <==> !valid)
    &&& (valid ==> result == Ok(source))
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
    let held = recovery matches Some(state) && state.suspended matches Some(binding)
        && state.validated && state.operation@ == operation@
        && binding.runtime@ == original.runtime@ && binding.image@ == original.image@
        && binding.bound_at@ == original.bound_at@ && binding.generation == original.generation
        && ((binding.boot is None && original.boot is None)
            || (binding.boot matches Some(a) && original.boot matches Some(b) && a@ == b@));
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

pub open spec fn unlaunched_image_source_result(
    phase: OpExecPhase, evidence: UnlaunchedEvidence, allowed: bool,
) -> bool {
    !allowed <==> phase is FencingRollback && !evidence.closed_launch
        && (evidence.target_launch || evidence.target_dispatch)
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
}
