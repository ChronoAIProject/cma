use cma_operation_runner::fenced_timeout::PhaseBError;
use cma_operation_runner::fenced_timeout::image_update_rules::{anchor_after_attempt, anchor_budget_ms, anchor_park_source, park_decision, AnchorNext, AnchorPark, ParkDecision, original_stop, start_target, target_stop, OriginalStop, StartTarget, TargetStop};
use vstd::prelude::*;
use cma_sandbox_contract::runtime::RuntimeTransitionAction;
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use cma_sandbox_domain::status::SandboxStatus;
use cma_operation_runner::fenced_timeout::image_update_rules::{
    anchor_deadline_ms, image_finality, image_leg, ImageIdentity, ImageLeg,
    image_update_event, ImageUpdateEvent,
    permit_source, refresh_guard, reuse_permit, ImagePermitKind, LaterEffects, PermitSource, RefreshGuard,
    exact_permit, permit_transition, launch_source, LaunchSource, PermitPin, TransitionBinding,
    TransitionPin,
    permit_write, PermitWrite, anchor_reservation, AnchorReservation,
    image_publication, ImagePublication, active_image_binding, PublishedBinding, ReopenBinding,
    memory_image_binding, MemoryImageWrite,
    dispatch_phase, image_boot_ready, image_credential, RollbackFields,
};

verus! {

pub fn replay_binds_the_original_permit<P, E>(read: Result<Option<P>, E>) {
    let ghost supplied = read;
    let plan = start_target(read);
    let ghost exact = match &plan {
        Ok(StartTarget::Replay(permit)) => supplied == Ok(Some(*permit)),
        Ok(StartTarget::ReadOriginalStop) => supplied == Ok(None),
        Err(error) => supplied == Err(*error),
    };
    let retained = start_target::<u64, u64>(Ok(Some(73)));
    let missing = start_target::<u64, u64>(Ok(None));
    let refused = start_target::<u64, u64>(Err(19));
    assert(retained matches Ok(StartTarget::Replay(73)));
    assert(exact && missing matches Ok(StartTarget::ReadOriginalStop)); // checks start_target_result with image_update_client::replay_binds_the_original_permit in fenced_timeout::image_update::boot_uses_the_retained_permit_or_confirms_original_stop
    assert(refused == Err(19));
}

pub fn an_unconfirmed_stop_has_no_direct_reservation<S, E>(read: Result<Option<S>, E>) {
    let ghost observed = read;
    let plan = original_stop(read);
    let ghost exact = match &plan {
        Ok(OriginalStop::ReserveTarget) => observed matches Ok(Some(_)),
        Ok(OriginalStop::SuspendThenReserve) => observed == Ok(None),
        Err(error) => observed == Err(*error),
    };
    let stopped = original_stop::<u64, u64>(Ok(Some(41)));
    let unconfirmed = original_stop::<u64, u64>(Ok(None));
    let refused = original_stop::<u64, u64>(Err(37));
    assert(stopped matches Ok(OriginalStop::ReserveTarget));
    assert(exact && unconfirmed matches Ok(OriginalStop::SuspendThenReserve)); // checks original_stop_result with image_update_client::an_unconfirmed_stop_has_no_direct_reservation in fenced_timeout::image_update::boot_uses_the_retained_permit_or_confirms_original_stop
    assert(refused == Err(37));
}


pub fn only_the_closed_launch_can_stop_the_target<P, E>(
    closed: Option<P>,
    original: Result<(), E>,
) {
    let ghost observed = original;
    let ghost permit = closed;
    let plan = target_stop(closed, original);
    let ghost exact = match &plan {
        TargetStop::StopTarget { closed_launch } => observed is Err && permit == Some(*closed_launch),
        TargetStop::OriginalAlreadyStopped { closed_launch } => observed is Ok && permit == *closed_launch,
        TargetStop::StopOriginal => observed is Err && permit is None,
    };
    let closed_target = target_stop(Some(73u64), Err(19u64));
    let unknown_target = target_stop(None::<u64>, Err(19u64));
    let still_keep_the_closed_launch = target_stop(Some(73u64), Ok::<(), u64>(()));
    assert(exact && closed_target matches TargetStop::StopTarget { closed_launch: 73 }); // checks target_stop_result with image_update_client::only_the_closed_launch_can_stop_the_target in fenced_timeout::image_update::target_finality_follows_the_launch_closure_and_source_stop
    assert(unknown_target is StopOriginal);
    assert(still_keep_the_closed_launch matches TargetStop::OriginalAlreadyStopped { closed_launch: Some(73) });
}


pub fn only_a_representable_positive_interval_opens_the_anchor(deadline: i64, now: i64) {
    let remaining = anchor_budget_ms(deadline, now);
    let maximum = anchor_budget_ms(i64::MAX, 0);
    let overflow = anchor_budget_ms(i64::MAX, -1);
    let equal = anchor_budget_ms(7, 7);
    let before = anchor_budget_ms(7, 6);
    assert((remaining is Some <==> (0 < deadline as int - now as int && deadline as int - now as int <= i64::MAX as int)) && maximum == Some(i64::MAX as u64) && overflow is None); // checks anchor_budget_result with image_update_client::only_a_representable_positive_interval_opens_the_anchor in fenced_timeout::image_update::anchor_budget_matches_the_existing_signed_subtraction
    assert(equal is None && before == Some(1));
    assert(remaining matches Some(ms) ==> ms as int == deadline as int - now as int);
}

pub fn custody_and_unverified_receipts_do_not_consult_the_clock<R, Delay, Wake>(
    attempt: Option<Result<R, PhaseBError<Delay, Wake>>>,
) {
    let ghost supplied = attempt;
    let next = anchor_after_attempt(attempt);
    let ghost exact = (next is Yield <==> supplied matches Some(Err(PhaseBError::CustodyLost)))
        && (next is RetainedRuntimeUnverified <==> supplied matches Some(Err(PhaseBError::RetainedRuntimeUnverified)))
        && (next matches AnchorNext::PublishReopen(receipt) ==> supplied == Some(Ok(receipt)))
        && (next is ReadServerTime <==> supplied is None ||
            (supplied matches Some(Err(error)) && !(error is CustodyLost || error is RetainedRuntimeUnverified)));
    let lost = anchor_after_attempt::<u64, u64, u64>(Some(Err(PhaseBError::CustodyLost)));
    let timed_out = anchor_after_attempt::<u64, u64, u64>(None);
    let failed = anchor_after_attempt::<u64, u64, u64>(Some(Err(PhaseBError::RetainedRuntimeUnverified)));
    let success = anchor_after_attempt::<u64, u64, u64>(Some(Ok(73)));
    assert(exact && lost is Yield && timed_out is ReadServerTime); // checks anchor_attempt_result with image_update_client::custody_and_unverified_receipts_do_not_consult_the_clock in fenced_timeout::image_update::custody_loss_and_unverified_runtime_skip_the_clock
    assert(failed is RetainedRuntimeUnverified && success matches AnchorNext::PublishReopen(73));
}


pub fn closed_launch_never_overrides_custody<P, Delay, Wake>(
    observed: Result<(), PhaseBError<Delay, Wake>>,
    original: Option<u64>,
    source: u64,
    closed: Option<P>,
) {
    let ghost reply = observed;
    let ghost launch = closed;
    let plan = anchor_park_source(observed, original, source, closed);
    let stale = anchor_park_source::<u64, u64, u64>(Err(PhaseBError::CustodyLost), Some(2), 2, Some(47));
    let other = anchor_park_source::<u64, u64, u64>(Err(PhaseBError::Fatal), Some(2), 2, Some(47));
    let unavailable = anchor_park_source::<u64, u64, u64>(Err(PhaseBError::RetryAfter(19)), Some(2), 2, None);
    let original_stopped = anchor_park_source::<u64, u64, u64>(Ok(()), Some(2), 2, None);
    let successor_stopped = anchor_park_source::<u64, u64, u64>(Ok(()), Some(2), 3, None);
    let missing_original_generation = anchor_park_source::<u64, u64, u64>(Ok(()), None, 2, None);
    assert((plan is SuspendAnchor ==> ((reply matches Err(error) && !(error is CustodyLost)) && launch is Some)) && (stale matches AnchorPark::Refuse(PhaseBError::CustodyLost))); // checks anchor_park_result with image_update_client::closed_launch_never_overrides_custody in fenced_timeout::image_update::closed_anchor_launch_never_authorizes_a_stale_writer
    assert(other is SuspendAnchor && unavailable matches AnchorPark::Refuse(PhaseBError::RetryAfter(19)));
    assert((plan is KeepOriginal <==> reply is Ok && original == Some(source)) && original_stopped is KeepOriginal);
    assert(successor_stopped is ParkSource && missing_original_generation is ParkSource);
}


pub fn displaced_reservation_cannot_reach_park<P, E>(observed: P, result: Result<bool, E>) {
    let ghost predecessor = observed;
    let ghost reread = result;
    let decision = park_decision(observed, result);
    let ghost exact = (decision == ParkDecision::Park(predecessor) <==> reread == Ok(true))
        && (decision is Yield <==> reread == Ok(false))
        && (decision matches ParkDecision::Refuse(error) ==> reread == Err(error));
    let displaced = park_decision::<u64, u64>(17, Ok(false));
    let current = park_decision::<u64, u64>(17, Ok(true));
    let failed = park_decision(17u64, Err(41u64));
    assert(exact && displaced is Yield); // checks park_decision_result with image_update_client::displaced_reservation_cannot_reach_park in fenced_timeout::image_update::park_rechecks_reservation_before_mutating_the_provider
    assert(current matches ParkDecision::Park(17) && failed matches ParkDecision::Refuse(41));
}

pub fn check_anchor_deadline(now: i64, deadline: i64) {
    let result = anchor_deadline_ms(now, deadline);
    let early = anchor_deadline_ms(1_000_000, 1_120_000);
    let late = anchor_deadline_ms(1_115_000, 1_120_000);
    let floor = anchor_deadline_ms(1, 1);
    let overflow = anchor_deadline_ms(i64::MAX - 59_999, i64::MAX);
    let zero = anchor_deadline_ms(0, 1);
    let ghost valid = now > 0 && deadline > 0 && now as int + 60_000 <= i64::MAX as int;
    let ghost bounded = result matches Some(end) ==>
        end as int <= now as int + 60_000 && (end == 1 || end as int + 15_000 <= deadline as int);
    assert((result is Some <==> valid) && bounded && early == Some(1_060_000) && late == Some(1_105_000) && floor == Some(1) && overflow is None && zero is None); // checks anchor_deadline_result with image_update_client::check_anchor_deadline in fenced_timeout::image_update::anchor_reserves_cleanup_time_even_after_the_boot_window
}

pub fn check_image_leg(kind: MajorOpKind, phase: OpExecPhase) {
    let selected = image_leg(kind, phase);
    let target = image_leg(MajorOpKind::UpdateSandboxImage, OpExecPhase::Executing);
    let rollback = image_leg(MajorOpKind::UpdateSandboxImage, OpExecPhase::FencingRollback);
    let wrong_kind = image_leg(MajorOpKind::ReviveSandbox, OpExecPhase::Executing);
    assert((selected is None <==> !(kind is UpdateSandboxImage)) && (target matches Some(ImageLeg::Target)) && (rollback matches Some(ImageLeg::Anchor)) && wrong_kind is None); // checks image_leg_result with image_update_client::check_image_leg in fenced_timeout::image_update::only_an_image_update_owns_the_two_legs
}

pub fn check_image_finality(
    admitted: ImageIdentity<'_>,
    stopped: ImageIdentity<'_>,
    original: u64,
    suspended: u64,
    launch: Option<&u64>,
) {
    let ghost expected = admitted;
    let ghost actual = stopped;
    let accepted = image_finality(admitted, stopped, original, suspended, launch);
    proof { reveal_strlit("op"); reveal_strlit("home"); }
    let original_stopped = image_finality(
        ImageIdentity { operation: "op", origin: 7, runtime: "home", target_generation: 9 },
        ImageIdentity { operation: "op", origin: 7, runtime: "home", target_generation: 9 },
        8, 8, None::<&u64>,
    );
    let unclosed = image_finality(
        ImageIdentity { operation: "op", origin: 7, runtime: "home", target_generation: 9 },
        ImageIdentity { operation: "op", origin: 7, runtime: "home", target_generation: 9 },
        8, 9, None::<&u64>,
    );
    let ghost exact = accepted <==> {
        &&& expected.origin == actual.origin
        &&& expected.operation@ == actual.operation@
        &&& expected.runtime@ == actual.runtime@
        &&& expected.target_generation == actual.target_generation
        &&& (suspended == original || (suspended == actual.target_generation && launch is Some))
    };
    assert(exact && original_stopped && !unclosed); // checks image_finality_result with image_update_client::check_image_finality in fenced_timeout::image_update::rollback_finality_requires_the_original_or_a_closed_target
}

pub fn check_image_event(before: SandboxStatus, after: SandboxStatus, rollback: bool, image: Option<&str>) {
    proof { reveal_strlit("target"); reveal_strlit(""); }
    let event = image_update_event(before, after, rollback, image);
    let success = image_update_event(SandboxStatus::Rotating, SandboxStatus::Active, false, Some("target"));
    let reversed = image_update_event(SandboxStatus::Rotating, SandboxStatus::Active, true, Some("target"));
    let paused = image_update_event(SandboxStatus::Rotating, SandboxStatus::Paused, true, None);
    let missing = image_update_event(SandboxStatus::Rotating, SandboxStatus::Active, false, Some(""));
    let ghost exact = (event is StatusOnly <==> !(before is Rotating && after is Active && !rollback))
        && (event matches ImageUpdateEvent::Rotated(saved) ==> image == Some(saved) && saved@.len() > 0);
    assert(exact && (success matches ImageUpdateEvent::Rotated(image) && image@ == "target"@) && reversed is StatusOnly && paused is StatusOnly && missing is MissingImage); // checks image_event_result with image_update_client::check_image_event in fenced_timeout::image_update::only_forward_activation_adds_rotated
}

pub fn check_permit_source(kind: ImagePermitKind) {
    let selected = permit_source(kind);
    let original = permit_source(ImagePermitKind::SuspendOriginal);
    let source = permit_source(ImagePermitKind::SuspendRollbackSource);
    let launch = permit_source(ImagePermitKind::StartTarget);
    let target = permit_source(ImagePermitKind::SuspendTarget);
    let rollback = permit_source(ImagePermitKind::StartAnchor);
    let anchor = permit_source(ImagePermitKind::SuspendAnchor);
    let ghost exact = (selected is Target <==> kind is SuspendTarget)
        && (selected is Suspended <==> kind is StartAnchor)
        && (selected is Anchor <==> kind is SuspendAnchor);
    assert(exact && original is Original && source is Original && launch is Original && target is Target && rollback is Suspended && anchor is Anchor); // checks permit_source_result with image_update_client::check_permit_source in fenced_timeout::image_update::six_slots_select_the_admitted_source
}

pub fn check_refresh_guard(kind: ImagePermitKind, running: bool, recovery: Option<(bool, bool)>, later: LaterEffects) {
    let ghost effects = later;
    let result = refresh_guard(kind, running, recovery, later);
    let open = refresh_guard(ImagePermitKind::SuspendTarget, true, None, LaterEffects {
        target_launch: true, rollback: false, anchor_launch: false,
    });
    let closed = refresh_guard(ImagePermitKind::SuspendTarget, false, None, LaterEffects {
        target_launch: true, rollback: true, anchor_launch: false,
    });
    let quiescent = refresh_guard(ImagePermitKind::SuspendRollbackSource, false, Some((false, true)), LaterEffects {
        target_launch: false, rollback: true, anchor_launch: false,
    });
    let ghost safe = (effects.anchor_launch ==> result is None)
        && (result matches Some(RefreshGuard::BeforeRollback) ==> !effects.rollback && kind is SuspendTarget)
        && (result matches Some(RefreshGuard::BeforeLaunch) ==> !effects.target_launch && !running && recovery == Some((false, true)));
    assert(safe && open matches Some(RefreshGuard::BeforeRollback) && closed is None && quiescent matches Some(RefreshGuard::BeforeLaunch)); // checks refresh_guard_result with image_update_client::check_refresh_guard in fenced_timeout::image_update::only_unconsumed_suspend_slots_can_refresh
}

pub fn check_reuse_permit(kind: ImagePermitKind, prior: Option<u64>) {
    let result = reuse_permit(kind, prior);
    let retained = reuse_permit(ImagePermitKind::StartTarget, Some(41u64));
    let refresh = reuse_permit(ImagePermitKind::SuspendTarget, Some(41u64));
    let absent = reuse_permit::<u64>(ImagePermitKind::StartTarget, None);
    assert((result is Ok <==> prior is Some && !(kind is SuspendTarget)) && (result matches Ok(saved) ==> prior == Some(saved)) && (result is Err ==> result == Err(prior)) && retained == Ok(41) && refresh == Err(Some(41)) && absent == Err(None)); // checks reuse_permit_result with image_update_client::check_reuse_permit in fenced_timeout::image_update::only_target_suspension_reobserves_an_existing_pin
}

pub fn check_exact_permit(left: PermitPin<'_>, right: PermitPin<'_>) {
    let ghost expected = left;
    let ghost observed = right;
    let exact = exact_permit(left, right);
    let matched = exact_permit(
        PermitPin { transition: TransitionPin { operation: "op", runtime: "rt", generation: 7,
            action: RuntimeTransitionAction::Suspend, uid: "uid", version: "1" }, predecessor: None },
        PermitPin { transition: TransitionPin { operation: "op", runtime: "rt", generation: 7,
            action: RuntimeTransitionAction::Suspend, uid: "uid", version: "1" }, predecessor: None },
    );
    let different = exact_permit(
        PermitPin { transition: TransitionPin { operation: "op", runtime: "rt", generation: 7,
            action: RuntimeTransitionAction::Suspend, uid: "uid", version: "1" }, predecessor: None },
        PermitPin { transition: TransitionPin { operation: "op", runtime: "rt", generation: 7,
            action: RuntimeTransitionAction::Suspend, uid: "uid", version: "2" }, predecessor: None },
    );
    proof { reveal_strlit("1"); reveal_strlit("2"); }
    let ghost valid = exact ==> expected.transition.version@ == observed.transition.version@
        && expected.transition.action == observed.transition.action
        && expected.transition.generation == observed.transition.generation
        && expected.transition.uid@ == observed.transition.uid@
        && expected.transition.operation@ == observed.transition.operation@
        && expected.transition.runtime@ == observed.transition.runtime@;
    assert(valid && matched && !different); // checks exact_permit_result with image_update_client::check_exact_permit in fenced_timeout::image_update::permit_replay_requires_exact_persisted_fields
}

pub fn check_permit_transition(expected: TransitionBinding<'_>, observed: TransitionPin<'_>, source: Option<u64>) {
    let ghost binding = expected;
    let ghost permit = observed;
    let result = permit_transition(expected, observed, source);
    proof { reveal_strlit("1"); reveal_strlit(""); }
    let launch = permit_transition(
        TransitionBinding { operation: "op", runtime: "rt", generation: 7,
            action: RuntimeTransitionAction::Resume, uid: "uid" },
        TransitionPin { operation: "op", runtime: "rt", generation: 7,
            action: RuntimeTransitionAction::Resume, uid: "uid", version: "1" }, Some(19u64),
    );
    let missing_version = permit_transition(
        TransitionBinding { operation: "op", runtime: "rt", generation: 7,
            action: RuntimeTransitionAction::Suspend, uid: "uid" },
        TransitionPin { operation: "op", runtime: "rt", generation: 7,
            action: RuntimeTransitionAction::Suspend, uid: "uid", version: "" }, None::<u64>,
    );
    let ghost same_transition = result is Ok ==> binding.uid@ == permit.uid@ && binding.operation@ == permit.operation@
        && binding.runtime@ == permit.runtime@ && binding.generation == permit.generation
        && permit.version@.len() > 0 && permit.action == binding.action && result == Ok(source);
    assert(same_transition && launch == Ok(Some(19)) && missing_version is Err); // checks permit_transition_result with image_update_client::check_permit_transition in fenced_timeout::image_update::transition_must_name_its_exact_launch_or_stop
}

pub fn check_launch_source(transition: TransitionPin<'_>, source: LaunchSource<'_>, home: &str, target: u64, original: &str, next: &str) {
    let ghost pin = transition;
    let ghost observed = source;
    let accepted = launch_source(transition, source, home, target, original, next);
    proof { reveal_strlit("old"); reveal_strlit("new"); }
    let stopped_target = launch_source(
        TransitionPin { operation: "op", runtime: "rt", generation: 7,
            action: RuntimeTransitionAction::Resume, uid: "uid", version: "1" },
        LaunchSource { uid: "uid", version: "1", generation: 7, home: "home", image: "new",
            request: "request", journal_recovery: false }, "home", 7, "old", "new",
    );
    let stale_image = launch_source(
        TransitionPin { operation: "op", runtime: "rt", generation: 7,
            action: RuntimeTransitionAction::Resume, uid: "uid", version: "1" },
        LaunchSource { uid: "uid", version: "1", generation: 7, home: "home", image: "old",
            request: "request", journal_recovery: false }, "home", 7, "old", "new",
    );
    let ghost safe = accepted ==> observed.home@ == home@ && observed.uid@ == pin.uid@
        && observed.version@ == pin.version@ && observed.generation == pin.generation
        && (pin.generation == target ==> observed.image@ == next@)
        && (pin.generation != target ==> observed.image@ == original@);
    assert(safe && stopped_target && !stale_image); // checks launch_source_result with image_update_client::check_launch_source in fenced_timeout::image_update::launch_predecessor_is_the_stopped_generation
}

pub fn check_permit_write(
    stored: Option<PermitPin<'_>>, prior: Option<PermitPin<'_>>, proposed: Option<PermitPin<'_>>,
) {
    let ghost present = stored;
    let ghost requested = proposed;
    let ghost previous = prior;
    let plan = permit_write(stored, prior, proposed);
    let pin = PermitPin { transition: TransitionPin { operation: "op", runtime: "rt", generation: 7,
        action: RuntimeTransitionAction::Suspend, uid: "uid", version: "1" }, predecessor: None };
    let stale = PermitPin { transition: TransitionPin { operation: "op", runtime: "rt", generation: 7,
        action: RuntimeTransitionAction::Suspend, uid: "uid", version: "2" }, predecessor: None };
    proof { reveal_strlit("1"); reveal_strlit("2"); }
    let replay = permit_write(None, None, None);
    let insert = permit_write(None, None, Some(pin));
    let stale_write = permit_write(Some(pin), Some(stale), Some(pin));
    let refresh = permit_write(Some(pin), Some(pin), Some(stale));
    let missing = permit_write(Some(pin), Some(pin), None);
    let ghost safe = (plan is Insert <==> present is None && previous is None && requested is Some)
        && (plan is CheckReplacement ==> (present matches Some(found) && previous matches Some(prior)
            && found.transition.version@ == prior.transition.version@
            && found.transition.uid@ == prior.transition.uid@ && requested is Some));
    assert(safe && replay is Replay && insert is Insert && stale_write is Superseded && refresh is CheckReplacement && missing is MissingProposal); // checks permit_write_result with image_update_client::check_permit_write in fenced_timeout::image_update::stale_prior_never_replaces_a_newer_suspend
}

pub fn check_anchor_reservation(held: AnchorReservation<'_>, current: Option<AnchorReservation<'_>>) {
    let ghost expected = held;
    let ghost observed = current;
    let retained = anchor_reservation(held, current);
    let leg = AnchorReservation {
        target: ImageIdentity { operation: "op", origin: 7, runtime: "rt", target_generation: 8 },
        suspended_generation: 7, closed_launch: None, generation: 9, deadline: 99,
    };
    let other = AnchorReservation {
        target: ImageIdentity { operation: "op", origin: 7, runtime: "rt", target_generation: 8 },
        suspended_generation: 7, closed_launch: None, generation: 9, deadline: 100,
    };
    let same = anchor_reservation(leg, Some(leg));
    let changed = anchor_reservation(leg, Some(other));
    let absent = anchor_reservation(leg, None);
    let ghost safe = retained ==> (observed matches Some(readback)
        && readback.deadline == expected.deadline && readback.generation == expected.generation
        && readback.target.origin == expected.target.origin
        && readback.suspended_generation == expected.suspended_generation);
    assert(safe && same && !changed && !absent); // checks anchor_reservation_result with image_update_client::check_anchor_reservation in fenced_timeout::image_update::anchor_recheck_rejects_a_changed_reservation
}

pub fn check_image_publication(rollback: bool, status: SandboxStatus) {
    let selected = image_publication(rollback, status);
    let forward = image_publication(false, SandboxStatus::Active);
    let restored = image_publication(true, SandboxStatus::Active);
    let paused = image_publication(true, SandboxStatus::Paused);
    let refused = image_publication(false, SandboxStatus::Paused);
    assert((selected is None <==> !(status is Active || rollback && status is Paused)) && forward matches Some(ImagePublication::Target) && restored matches Some(ImagePublication::Restored) && paused matches Some(ImagePublication::Paused) && refused is None); // checks image_publication_result with image_update_client::check_image_publication in fenced_timeout::image_update::only_rollback_can_publish_paused
}

pub fn check_active_image_binding(
    image: &str, generation: u64, dispatch: ReopenBinding<'_>, binding: Option<PublishedBinding<'_>>,
) {
    let ghost requested = dispatch;
    let ghost actual = binding;
    let accepted = active_image_binding(image, generation, dispatch, binding);
    let exact = active_image_binding("new", 9,
        ReopenBinding { runtime: "rt", generation: 9, boot: "boot" },
        Some(PublishedBinding { runtime: "rt", generation: Some(9), boot: Some("boot"), image: "new", bound_at: "at" }),
    );
    let stale = active_image_binding("new", 9,
        ReopenBinding { runtime: "rt", generation: 8, boot: "boot" },
        Some(PublishedBinding { runtime: "rt", generation: Some(9), boot: Some("boot"), image: "new", bound_at: "at" }),
    );
    let ghost safe = accepted ==> (actual matches Some(bound)
        && bound.runtime@ == requested.runtime@ && bound.image@ == image@
        && bound.boot == Some(requested.boot) && bound.generation == Some(generation)
        && requested.generation == generation);
    assert(safe && exact && !stale); // checks active_image_binding_result with image_update_client::check_active_image_binding in fenced_timeout::image_update::publication_requires_the_dispatched_receiver
}

pub fn check_memory_image_binding(
    target: &str, source: u64, high_water: u64, binding: PublishedBinding<'_>,
    attached: Option<PublishedBinding<'_>>, original: Option<&str>, rollback: Option<&str>, at: &str,
) {
    let ghost retained = binding;
    let plan = memory_image_binding(target, source, high_water, binding, attached, original, rollback, at);
    let bound_now = memory_image_binding("new", 7, 7,
        PublishedBinding { runtime: "rt", generation: Some(8), boot: Some("boot"), image: "new", bound_at: "at" },
        None, Some("old"), Some("old"), "at");
    let missing = memory_image_binding("new", 7, 7,
        PublishedBinding { runtime: "rt", generation: Some(8), boot: None, image: "new", bound_at: "at" },
        None, Some("old"), Some("old"), "at");
    let ghost safe = (plan is Bind ==> (retained.generation matches Some(generation)
        && generation as int == high_water as int + 1) && rollback is Some && original == rollback
        && retained.bound_at@ == at@ && retained.boot is Some)
        && (plan is Retain ==> attached is Some && retained.generation == Some(high_water));
    assert(safe && bound_now is Bind && missing is Refuse); // checks memory_image_binding_result with image_update_client::check_memory_image_binding in fenced_timeout::image_update::memory_publication_requires_the_pinned_generation
}

pub fn check_dispatch_phase(phase: OpExecPhase, fields: RollbackFields) {
    let ghost evidence = fields;
    let allowed = dispatch_phase(phase, fields);
    let clean = dispatch_phase(OpExecPhase::Executing, RollbackFields {
        cause: false, reservation: false, dispatch: false, source_stop: false,
        target_stop: false, anchor_launch: false, anchor_stop: false,
    });
    let stale = dispatch_phase(OpExecPhase::Executing, RollbackFields {
        cause: false, reservation: false, dispatch: false, source_stop: false,
        target_stop: false, anchor_launch: false, anchor_stop: true,
    });
    let ghost safe = (allowed && phase is Executing ==> !evidence.anchor_stop && !evidence.anchor_launch
        && !evidence.target_stop && !evidence.reservation && !evidence.cause
        && !evidence.dispatch && !evidence.source_stop) && (phase is FencingRollback ==> allowed);
    assert(safe && clean && !stale); // checks dispatch_phase_result with image_update_client::check_dispatch_phase in fenced_timeout::image_update::executing_rejects_every_rollback_marker
}

pub fn check_image_boot_ready(ready: bool, pending: bool, original: Option<&str>, boot: &str) {
    let eligible = image_boot_ready(ready, pending, original, boot);
    let fresh = image_boot_ready(true, false, None, "boot");
    let repeated = image_boot_ready(true, false, Some("boot"), "boot");
    assert((eligible <==> ready && !pending && original != Some(boot)) && fresh && !repeated); // checks image_boot_ready_result with image_update_client::check_image_boot_ready in fenced_timeout::image_update::boot_requires_install_restore_and_fresh_identity
}

pub fn check_image_credential(managed: bool, expires: Option<u64>, deadline: i64) {
    let allowed = image_credential(managed, expires, deadline);
    let past = image_credential(true, Some(2), 1_999);
    let equal = image_credential(true, Some(2), 2_000);
    let unchecked = image_credential(false, None, 2_000);
    let ghost valid = allowed && managed ==> (expires matches Some(end) && deadline >= 0 && (deadline as int) < end as int * 1_000);
    assert(valid && past && !equal && unchecked); // checks image_credential_result with image_update_client::check_image_credential in fenced_timeout::image_update::managed_credentials_cover_the_entire_leg
}
}
