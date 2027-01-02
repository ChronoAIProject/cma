use cma_operation_runner::fenced_timeout::{Confirmed, PhaseBError};
use cma_operation_runner::fenced_timeout::image_update_rules::{anchor_after_attempt, anchor_budget_ms, anchor_park_source, park_decision, AnchorNext, AnchorPark, ParkDecision, original_stop, start_target, target_stop, OriginalStop, StartTarget, TargetStop};
use vstd::prelude::*;
use cma_sandbox_contract::runtime::RuntimeTransitionAction;
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus, WorktreeStatus};
use cma_operation_runner::fenced_timeout::image_update_rules::{
    anchor_deadline_ms, image_finality, image_leg, ImageIdentity, ImageLeg,
    image_update_event, ImageUpdateEvent,
    permit_source, refresh_guard, reuse_permit, ImagePermitKind, LaterEffects, PermitSource, RefreshGuard,
    permit_generation, PermitAnchorGenerations,
    exact_permit, permit_transition, launch_source, LaunchSource, PermitPin, TransitionBinding,
    TransitionPin,
    permit_write, PermitWrite, anchor_reservation, AnchorReservation,
    plan_permit_change, PermitEntry, PermitRevision, PermitChange,
    original_provider_generation, OriginalProvider, validate_image_permit, PermitAuthority, PermitValidation,
    confirmed_image_permit, original_suspend, prepared_image_permit, unpublished_suspend,
    OriginalSuspend, PreparedImagePermit, UnpublishedSuspend,
    prepared_predecessor, stopped_home, stopped_provider, unpublished_source, StoppedProvider, UnpublishedSource,
    unpublished_continuation, UnpublishedPermit, UnpublishedStep,
    image_terminal_parent, image_terminal_write, ImageTerminalParent, ImageTerminalLeg,
    image_target_read, stored_anchor, closed_target, reserve_anchor, ImageTargetRead, ReserveAnchor,
    dispatch_receiver, dispatch_predecessor, dispatch_write, DispatchIdentity, DispatchCheck, DispatchWrite,
    image_participant, image_worktree, unlaunched_image_source, ImageParticipant, UnlaunchedEvidence,
    inspect_image_predecessor, image_permit_request, ImagePermitRequest,
    image_publication, ImagePublication, active_image_binding, PublishedBinding, ReopenBinding,
    memory_image_binding, MemoryImageEvidence, MemoryImageWrite,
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
    assert(exact && (retained matches Ok(StartTarget::Replay(73))) && missing matches Ok(StartTarget::ReadOriginalStop)); // checks start_target_result with image_update_client::replay_binds_the_original_permit in fenced_timeout::image_update::boot_uses_the_retained_permit_or_confirms_original_stop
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
    assert(exact && (closed_target matches TargetStop::StopTarget { closed_launch: 73 }) && unknown_target is StopOriginal); // checks target_stop_result with image_update_client::only_the_closed_launch_can_stop_the_target in fenced_timeout::image_update::target_finality_follows_the_launch_closure_and_source_stop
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
    let ghost outcome = next;
    let ghost exact = (next is Yield <==> supplied matches Some(Err(PhaseBError::CustodyLost)))
        && (next is RetainedRuntimeUnverified <==> supplied matches Some(Err(PhaseBError::RetainedRuntimeUnverified)))
        && (outcome matches AnchorNext::PublishReopen(receipt) ==> supplied == Some(Ok(receipt)))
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
    let ghost selected = decision;
    let ghost exact = (decision == ParkDecision::Park(predecessor) <==> (reread matches Ok(held) && held))
        && (decision is Yield <==> (reread matches Ok(held) && !held))
        && (selected matches ParkDecision::Refuse(error) ==> reread == Err(error));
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
    let ghost exact = accepted <==> (
        expected.origin == actual.origin
        && expected.operation@ == actual.operation@
        && expected.runtime@ == actual.runtime@
        && expected.target_generation == actual.target_generation
        && (suspended == original || (suspended == actual.target_generation && launch is Some))
    );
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
        && (result matches Some(RefreshGuard::BeforeLaunch) ==> !effects.target_launch && !running
            && (recovery matches Some((boot, stopped)) && !boot && stopped));
    assert(safe && (open matches Some(RefreshGuard::BeforeRollback)) && closed is None && quiescent matches Some(RefreshGuard::BeforeLaunch)); // checks refresh_guard_result with image_update_client::check_refresh_guard in fenced_timeout::image_update::only_unconsumed_suspend_slots_can_refresh
}

pub fn check_reuse_permit(kind: ImagePermitKind, prior: Option<u64>) {
    let result = reuse_permit(kind, prior);
    let retained = reuse_permit(ImagePermitKind::StartTarget, Some(41u64));
    let refresh = reuse_permit(ImagePermitKind::SuspendTarget, Some(41u64));
    let absent = reuse_permit::<u64>(ImagePermitKind::StartTarget, None);
    assert((result is Ok <==> prior is Some && !(kind is SuspendTarget)) && (result matches Ok(saved) ==> prior == Some(saved)) && (result is Err ==> result == Err(prior)) && retained == Ok(41) && refresh == Err(Some(41)) && absent == Err(None)); // checks reuse_permit_result with image_update_client::check_reuse_permit in fenced_timeout::image_update::only_target_suspension_reobserves_an_existing_pin
}

spec fn same_transition_fields(a: TransitionPin<'_>, b: TransitionPin<'_>) -> bool {
    a.operation@ == b.operation@ && a.runtime@ == b.runtime@ && a.generation == b.generation
        && a.action == b.action && a.uid@ == b.uid@ && a.version@ == b.version@
}

spec fn same_permit_fields(a: PermitPin<'_>, b: PermitPin<'_>) -> bool {
    same_transition_fields(a.transition, b.transition) && match (a.predecessor, b.predecessor) {
        (Some(x), Some(y)) => x.request@ == y.request@ && x.journal_recovery == y.journal_recovery
            && x.image@ == y.image@ && x.home@ == y.home@ && x.generation == y.generation
            && x.uid@ == y.uid@ && x.version@ == y.version@,
        (None, None) => a.predecessor is None && b.predecessor is None,
        _ => a.predecessor is None && b.predecessor is None,
    }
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
    let pin = PermitPin {
        transition: TransitionPin { operation: "op", runtime: "rt", generation: 7,
            action: RuntimeTransitionAction::Resume, uid: "uid", version: "1" },
        predecessor: Some(LaunchSource { uid: "uid", version: "1", generation: 7, home: "home",
            image: "old", request: "request", journal_recovery: false }),
    };
    let changed = PermitPin { transition: pin.transition, predecessor: Some(LaunchSource {
        uid: "uid", version: "1", generation: 7, home: "home", image: "old",
        request: "request", journal_recovery: true,
    }) };
    let retained = exact_permit(pin, pin);
    let different_policy = exact_permit(pin, changed);
    let ghost valid = exact <==> same_permit_fields(expected, observed);
    assert(valid && matched && !different && retained && !different_policy); // checks exact_permit_result with image_update_client::check_exact_permit in fenced_timeout::image_update::permit_replay_requires_exact_persisted_fields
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
    let missing_source = permit_transition(
        TransitionBinding { operation: "op", runtime: "rt", generation: 7,
            action: RuntimeTransitionAction::Resume, uid: "uid" },
        TransitionPin { operation: "op", runtime: "rt", generation: 7,
            action: RuntimeTransitionAction::Resume, uid: "uid", version: "1" }, None::<u64>,
    );
    let ghost same_transition = result is Ok ==> binding.uid@ == permit.uid@ && binding.operation@ == permit.operation@
        && binding.runtime@ == permit.runtime@ && binding.generation == permit.generation
        && permit.version@.len() > 0 && permit.action == binding.action && result == Ok(source)
        && (source is Some <==> binding.action is Resume);
    assert(same_transition && launch == Ok(Some(19)) && missing_version is Err && missing_source is Err); // checks permit_transition_result with image_update_client::check_permit_transition in fenced_timeout::image_update::transition_must_name_its_exact_launch_or_stop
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
    let replay_match = permit_write(Some(pin), None, Some(pin));
    let replay_drift = permit_write(Some(pin), None, Some(stale));
    let refresh = permit_write(Some(pin), Some(pin), Some(stale));
    let missing = permit_write(Some(pin), Some(pin), None);
    let ghost safe = (plan is Insert <==> present is None && previous is None && requested is Some)
        && (plan is CheckReplacement ==> (present matches Some(found) && previous matches Some(prior)
            && same_permit_fields(found, prior) && requested is Some))
        && (plan is Replay && requested is Some ==> (present matches Some(found) && requested matches Some(candidate) && same_permit_fields(found, candidate)));
    assert(safe && replay is Replay && insert is Insert && stale_write is Superseded && refresh is CheckReplacement && missing is MissingProposal && replay_match is Replay && replay_drift is Superseded); // checks permit_write_result with image_update_client::check_permit_write in fenced_timeout::image_update::stale_prior_never_replaces_a_newer_suspend
}

pub fn check_permit_generation(
    source: PermitSource, original: Result<u64, u64>, target: u64,
    anchor: Option<PermitAnchorGenerations>, missing: u64,
) {
    let ghost role = source;
    let observed = permit_generation(source, original, target, anchor, missing);
    let leg = Some(PermitAnchorGenerations { suspended_generation: 7, generation: 9 });
    let error = permit_generation(PermitSource::Original, Err(43u64), 8, leg, 41);
    let current = permit_generation(PermitSource::Target, Err(43u64), 8, leg, 41);
    let source = permit_generation(PermitSource::Suspended, Err(43u64), 8, leg, 41);
    let rollback = permit_generation(PermitSource::Anchor, Err(43u64), 8, leg, 41);
    let absent = permit_generation(PermitSource::Suspended, Ok(7), 8, None, 41u64);
    let ghost exact = (role is Original ==> observed == original)
        && (role is Target ==> observed == Ok(target))
        && match anchor {
            Some(leg) => (role is Suspended ==> observed == Ok(leg.suspended_generation))
                && (role is Anchor ==> observed == Ok(leg.generation)),
            None => (role is Anchor || role is Suspended) ==> observed == Err(missing),
        };
    assert(exact && error == Err(43) && current == Ok(8) && source == Ok(7) && rollback == Ok(9) && absent == Err(41)); // checks permit_generation_result with image_update_client::check_permit_generation in fenced_timeout::image_update::six_slots_select_the_admitted_source
}

pub fn check_confirmed_image_permit(observed: Confirmed<Option<u64>>) {
    let result = confirmed_image_permit(observed);
    let applied = confirmed_image_permit(Confirmed::Applied(Some(17u64)));
    let absent = confirmed_image_permit(Confirmed::Replayed(None::<u64>));
    let stale = confirmed_image_permit(Confirmed::<Option<u64>>::StaleFence);
    let displaced = confirmed_image_permit(Confirmed::<Option<u64>>::Superseded);
    let ghost retained = match observed {
        Confirmed::Applied(value) | Confirmed::Replayed(value) => result == Ok(value),
        _ => result is Err,
    };
    assert(retained && applied == Ok(Some(17)) && absent == Ok(None) && stale == Err(()) && displaced == Err(())); // checks confirmed_image_permit_result with image_update_client::check_confirmed_image_permit in fenced_timeout::image_update::confirmed_permit_keeps_absence_distinct_from_stale_custody
}

pub fn check_prepared_image_permit(prior: Option<u64>, prepared: Result<u64, u64>, drift: bool) {
    let plan = prepared_image_permit(prior, prepared, drift);
    let ghost selected = plan;
    let retained = prepared_image_permit(Some(17u64), Err::<u64, u64>(41), true);
    let refused = prepared_image_permit(None::<u64>, Err::<u64, u64>(41), true);
    let ordinary_error = prepared_image_permit(Some(17u64), Err::<u64, u64>(41), false);
    let proposal = prepared_image_permit(Some(17u64), Ok::<u64, u64>(29), true);
    let ghost exact = match selected {
        Ok(PreparedImagePermit::Retain(pin)) => drift && prepared is Err && prior == Some(pin),
        Ok(PreparedImagePermit::Prepare { transition, prior: previous }) => prepared == Ok(transition) && previous == prior,
        Err(error) => prepared == Err(error) && (!drift || prior is None),
    };
    assert(exact && (retained matches Ok(PreparedImagePermit::Retain(17))) && (refused matches Err(41)) && (ordinary_error matches Err(41)) && (proposal matches Ok(PreparedImagePermit::Prepare { transition: 29, prior: Some(17) }))); // checks prepared_image_permit_result with image_update_client::check_prepared_image_permit in fenced_timeout::image_update::only_provider_drift_can_reuse_the_prior_suspend
}

pub fn check_original_suspend(recovery: Option<(u64, bool)>, quiescent: bool) {
    let plan = original_suspend(recovery, quiescent);
    let ordinary = original_suspend(None::<(u64, bool)>, false);
    let booted = original_suspend(Some((17u64, true)), true);
    let blocked = original_suspend(Some((17u64, true)), false);
    let unpublished = original_suspend(Some((17u64, false)), true);
    let ghost exact = (plan is Retry <==> recovery is Some && !quiescent)
        && (plan matches OriginalSuspend::Inspect(state) ==> quiescent
            && (recovery matches Some((saved, boot)) && saved == state && !boot));
    assert(exact && ordinary is Ordinary && booted is Ordinary && blocked is Retry && (unpublished matches OriginalSuspend::Inspect(17))); // checks original_suspend_result with image_update_client::check_original_suspend in fenced_timeout::image_update::unpublished_sources_prove_stop_before_provider_mutation
}

pub fn check_unpublished_suspend(prior: Option<u64>, stopped: bool) {
    let plan = unpublished_suspend(prior, stopped);
    let stopped_now = unpublished_suspend(Some(17u64), true);
    let held = unpublished_suspend(Some(17u64), false);
    let absent = unpublished_suspend(None::<u64>, true);
    let ghost exact = (plan is Stopped <==> prior is Some && stopped)
        && (plan matches UnpublishedSuspend::Refresh(pin) ==> prior == Some(pin) && !stopped);
    assert(exact && stopped_now is Stopped && (held matches UnpublishedSuspend::Refresh(17)) && absent is Reserve); // checks unpublished_suspend_result with image_update_client::check_unpublished_suspend in fenced_timeout::image_update::unpublished_sources_prove_stop_before_provider_mutation
}

pub fn check_inspect_image_predecessor(action: RuntimeTransitionAction) {
    let inspect = inspect_image_predecessor(action);
    let launch = inspect_image_predecessor(RuntimeTransitionAction::Resume);
    let stop = inspect_image_predecessor(RuntimeTransitionAction::Suspend);
    assert((inspect <==> action is Resume) && launch && !stop); // checks inspect_image_predecessor_result with image_update_client::check_inspect_image_predecessor in fenced_timeout::image_update::resume_inspects_the_source_and_refresh_requires_a_prior
}

pub fn check_image_permit_request(prior: Option<u64>, proposed: u64) {
    let request = image_permit_request(prior, proposed);
    let insert = image_permit_request(None, 19u64);
    let refresh = image_permit_request(Some(17u64), 19u64);
    let ghost exact = (request matches ImagePermitRequest::Reserve(value) ==> prior is None && value == proposed)
        && (request matches ImagePermitRequest::Refresh { prior: old, proposed: new }
            ==> prior == Some(old) && new == proposed);
    assert(exact && (insert matches ImagePermitRequest::Reserve(19)) && (refresh matches ImagePermitRequest::Refresh { prior: 17, proposed: 19 })); // checks image_permit_request_result with image_update_client::check_image_permit_request in fenced_timeout::image_update::resume_inspects_the_source_and_refresh_requires_a_prior
}

pub fn check_stopped_provider(
    generation: u64, image: Option<&str>, observed: Option<StoppedProvider<'_, u64>>,
) {
    let ghost request = observed;
    let selected = stopped_provider(generation, image, observed);
    let accepted = stopped_provider(7, Some("old"), Some(StoppedProvider {
        source: 17u64, generation: 7, image: "old", home: "home",
    }));
    let stale = stopped_provider(8, Some("old"), Some(StoppedProvider {
        source: 17u64, generation: 7, image: "old", home: "home",
    }));
    let absent = stopped_provider(7, None, Some(StoppedProvider {
        source: 17u64, generation: 7, image: "old", home: "home",
    }));
    let ghost exact = selected is Some ==> (request matches Some(recorded)
        && selected == Some((recorded.source, recorded.home)) && recorded.generation == generation
        && (image matches Some(expected) && recorded.image@ == expected@));
    assert(exact && accepted == Some((17, "home")) && stale is None && absent is None); // checks stopped_provider_result with image_update_client::check_stopped_provider in fenced_timeout::image_update::scoped_predecessor_must_match_the_adopted_source
}

pub fn check_stopped_home(source: (u64, &str), home: Option<&str>) {
    let retained = stopped_home(source, home);
    let accepted = stopped_home((17u64, "home"), Some("home"));
    let missing = stopped_home((17u64, "home"), None);
    let changed = stopped_home((17u64, "home"), Some("other"));
    proof { reveal_strlit("home"); reveal_strlit("other"); }
    let ghost exact = retained is Some ==> (home matches Some(expected)
        && expected@ == source.1@ && retained == Some(source.0));
    assert(exact && accepted == Some(17) && missing is None && changed is None); // checks stopped_home_result with image_update_client::check_stopped_home in fenced_timeout::image_update::scoped_predecessor_must_match_the_adopted_source
}

pub fn check_prepared_predecessor(uid: &str, version: &str, source_uid: &str, source_version: &str) {
    let accepted = prepared_predecessor(uid, version, source_uid, source_version);
    proof { reveal_strlit("1"); reveal_strlit("2"); }
    let same = prepared_predecessor("uid", "1", "uid", "1");
    let stale = prepared_predecessor("uid", "1", "uid", "2");
    assert((accepted <==> source_uid@ == uid@ && source_version@ == version@) && same && !stale); // checks prepared_predecessor_result with image_update_client::check_prepared_predecessor in fenced_timeout::image_update::scoped_predecessor_must_match_the_adopted_source
}

pub fn check_unpublished_source(observed: Option<UnpublishedSource>) {
    let retained = unpublished_source(observed);
    let exact = UnpublishedSource { recovery: true, home: true, suspended: true, running: false };
    let current = unpublished_source(Some(exact));
    let started = unpublished_source(Some(UnpublishedSource { running: true, ..exact }));
    let moved = unpublished_source(Some(UnpublishedSource { home: false, ..exact }));
    let absent = unpublished_source(None);
    let ghost allowed = retained ==> (observed matches Some(source)
        && source.recovery && source.home && source.suspended && !source.running);
    assert(allowed && current && !started && !moved && !absent); // checks unpublished_source_result with image_update_client::check_unpublished_source in fenced_timeout::image_update::unpublished_source_must_survive_the_second_read
}

pub fn check_unpublished_continuation(
    source: Option<UnpublishedSource>, held: PermitPin<'_>, read: UnpublishedPermit<'_>,
) {
    let ghost observed = read;
    let step = unpublished_continuation(source, held, read);
    let retained = Some(UnpublishedSource { recovery: true, home: true, suspended: true, running: false });
    let pin = PermitPin { transition: TransitionPin { operation: "op", runtime: "rt", generation: 7,
        action: RuntimeTransitionAction::Suspend, uid: "uid", version: "1" }, predecessor: None };
    let stale = PermitPin { transition: TransitionPin { version: "2", ..pin.transition }, predecessor: None };
    proof { reveal_strlit("1"); reveal_strlit("2"); }
    let first = unpublished_continuation(retained, pin, UnpublishedPermit::Pending);
    let changed = unpublished_continuation(None, pin, UnpublishedPermit::Pending);
    let missing = unpublished_continuation(retained, pin, UnpublishedPermit::Missing);
    let same = unpublished_continuation(retained, pin, UnpublishedPermit::Observed(pin));
    let different = unpublished_continuation(retained, pin, UnpublishedPermit::Observed(stale));
    let ghost allowed = !(step is Refuse) ==> (source matches Some(actual)
        && actual.recovery && actual.home && actual.suspended && !actual.running);
    let ghost exact = step is Suspend ==> (observed matches UnpublishedPermit::Observed(current)
        && same_permit_fields(held, current));
    assert(allowed && exact && first is ReadPermit && changed is Refuse && missing is Refuse && same is Suspend && different is Refuse); // checks unpublished_continuation_result with image_update_client::check_unpublished_continuation in fenced_timeout::image_update::unpublished_source_must_survive_the_second_read
}

pub fn check_original_provider(
    operation: &str, original: PublishedBinding<'_>, recovery: Option<OriginalProvider<'_>>,
) {
    let generation = original_provider_generation(operation, original, recovery);
    let pin = PublishedBinding { runtime: "runtime", image: "old", generation: Some(7), boot: None, bound_at: "at" };
    let verified = OriginalProvider { operation: "op", validated: true, suspended: Some(pin), provider_generation: 6 };
    let recorded = original_provider_generation("op", pin, None);
    let physical = original_provider_generation("op", pin, Some(verified));
    let wrong = original_provider_generation("op", pin, Some(OriginalProvider { suspended: None, ..verified }));
    let ghost exact = match recovery {
        None => generation == original.generation,
        Some(state) => generation is Some ==> state.validated && state.operation@ == operation@
            && generation == Some(state.provider_generation)
            && (state.suspended matches Some(actual) && actual.runtime@ == original.runtime@
                && actual.generation == original.generation && actual.bound_at@ == original.bound_at@
                && actual.image@ == original.image@
                && match (actual.boot, original.boot) {
                    (None, None) => actual.boot is None,
                    (Some(a), Some(b)) => a@ == b@,
                    _ => actual.boot is None && original.boot is None,
                }),
    };
    assert(exact && recorded == Some(7) && physical == Some(6) && wrong is None); // checks original_provider_result with image_update_client::check_original_provider in fenced_timeout::image_update::provider_generation_requires_the_exact_suspended_binding
}

pub fn check_permit_validation(
    authority: PermitAuthority<'_>, generation: Result<u64, u64>, permit: Option<PermitPin<'_>>,
    conflict: u64,
) {
    let result = validate_image_permit(authority, generation, permit, conflict);
    let ghost observed = result;
    let launch = PermitAuthority { operation: "op", runtime: "rt", action: RuntimeTransitionAction::Resume, uid: Some("uid") };
    let saved = PermitPin {
        transition: TransitionPin { operation: "op", runtime: "rt", generation: 7,
            action: RuntimeTransitionAction::Resume, uid: "uid", version: "1" },
        predecessor: Some(LaunchSource { uid: "uid", version: "1", generation: 7,
            home: "home", image: "old", request: "request", journal_recovery: false }),
    };
    proof { reveal_strlit("1"); }
    let missing_uid = validate_image_permit(PermitAuthority { uid: None, ..launch }, Ok(7), None, 41u64);
    let refused_generation = validate_image_permit(PermitAuthority { uid: None, ..launch }, Err(43u64), None, 41);
    let absent = validate_image_permit(launch, Ok(7), None, 41u64);
    let read = validate_image_permit(launch, Ok(7), Some(saved), 41u64);
    let wrong_generation = validate_image_permit(launch, Ok(8), Some(saved), 41u64);
    let ghost matched = read;
    let ghost priorities = match generation {
        Err(error) => observed == Err(error),
        Ok(_) => (authority.uid is None ==> observed == Err(conflict))
            && (authority.uid is Some && permit is None ==> observed matches Ok(PermitValidation::Ready)),
    };
    let ghost accepted = observed is Ok && permit is Some ==> (permit matches Some(pin)
        && generation == Ok(pin.transition.generation)
        && pin.transition.operation@ == authority.operation@
        && pin.transition.runtime@ == authority.runtime@
        && (authority.uid matches Some(uid) && pin.transition.uid@ == uid@)
        && pin.transition.action == authority.action && pin.transition.version@.len() > 0
        && (pin.predecessor is Some <==> authority.action is Resume)
        && match observed {
            Ok(PermitValidation::Ready) => pin.predecessor is None,
            Ok(PermitValidation::ReadHome { transition, source }) =>
                pin.predecessor == Some(source) && pin.transition == transition,
            Err(_) => observed is Err,
        });
    assert(priorities && accepted && (missing_uid matches Err(41)) && (refused_generation matches Err(43)) && (absent matches Ok(PermitValidation::Ready)) && (matched matches Ok(PermitValidation::ReadHome { transition, source }) && transition == saved.transition && Some(source) == saved.predecessor) && (wrong_generation matches Err(41))); // checks permit_validation_result with image_update_client::check_permit_validation in fenced_timeout::image_update::launch_validation_refuses_in_the_store_order
}

pub fn check_permit_change(
    revision: PermitRevision<'_, u64>, kind: ImagePermitKind, running: bool,
    recovery: Option<(bool, bool)>, later: LaterEffects, validation: Result<(), u64>,
) {
    let ghost inputs = revision;
    let ghost fields = later;
    let plan = plan_permit_change(revision, kind, running, recovery, later, validation);
    let ghost observed = plan;
    let ghost exact = match observed {
        Ok(PermitChange::Replace { prior, permit, guard }) => {
            &&& validation is Ok
            &&& (inputs.stored matches Some(stored) && inputs.prior matches Some(previous)
                && inputs.proposed matches Some(next) && previous.value == prior && next.value == permit
                && same_permit_fields(stored.pin, previous.pin) && !same_permit_fields(next.pin, previous.pin))
            &&& !fields.anchor_launch
            &&& (guard is BeforeRollback ==> kind is SuspendTarget && !fields.rollback)
            &&& (guard is BeforeLaunch ==> (kind is SuspendOriginal || kind is SuspendRollbackSource)
                && !running && !fields.target_launch && (recovery matches Some((boot, stopped)) && !boot && stopped))
        },
        Ok(PermitChange::Replay(value)) => value == match inputs.stored {
            Some(entry) => Some(entry.value),
            None => None,
        },
        Ok(PermitChange::Insert(value)) => inputs.stored is None && inputs.prior is None
            && (inputs.proposed matches Some(entry) && value == entry.value),
        Err(error) => validation == Err(error) && inputs.prior is Some && !fields.anchor_launch,
        _ => !(observed is Err),
    };
    let previous = 17u64;
    let proposed = 18u64;
    let pin = PermitPin { transition: TransitionPin { operation: "op", runtime: "rt", generation: 7,
        action: RuntimeTransitionAction::Suspend, uid: "uid", version: "1" }, predecessor: None };
    let replacement = PermitPin { transition: TransitionPin { version: "2", ..pin.transition }, predecessor: None };
    proof { reveal_strlit("1"); reveal_strlit("2"); }
    let writable = plan_permit_change(PermitRevision {
        stored: Some(PermitEntry { value: &previous, pin }),
        prior: Some(PermitEntry { value: &previous, pin }),
        proposed: Some(PermitEntry { value: &proposed, pin: replacement }),
    }, ImagePermitKind::SuspendTarget, true, None,
        LaterEffects { target_launch: true, rollback: false, anchor_launch: false }, Ok::<(), u64>(()));
    let closed = plan_permit_change(PermitRevision {
        stored: Some(PermitEntry { value: &previous, pin }),
        prior: Some(PermitEntry { value: &previous, pin }),
        proposed: Some(PermitEntry { value: &proposed, pin: replacement }),
    }, ImagePermitKind::SuspendTarget, true, None,
        LaterEffects { target_launch: true, rollback: true, anchor_launch: false }, Err(41u64));
    let invalid = plan_permit_change(PermitRevision {
        stored: Some(PermitEntry { value: &previous, pin }),
        prior: Some(PermitEntry { value: &previous, pin }),
        proposed: Some(PermitEntry { value: &previous, pin }),
    }, ImagePermitKind::SuspendTarget, true, None,
        LaterEffects { target_launch: true, rollback: false, anchor_launch: false }, Err(41u64));
    let ghost allowed = writable;
    assert(exact && (allowed matches Ok(PermitChange::Replace { prior, permit, guard }) && *prior == 17 && *permit == 18 && guard is BeforeRollback) && (closed matches Ok(PermitChange::Superseded)) && invalid == Err(41)); // checks permit_change_result with image_update_client::check_permit_change in fenced_timeout::image_update::refresh_requires_the_exact_prior_and_a_still_open_suspend
}

pub fn check_image_target_read(operation: &str, origin: u64, generation: u64, target: ImageTargetRead<'_>) {
    let accepted = image_target_read(operation, origin, generation, target);
    let saved = ImageTargetRead { operation: "op", origin: 7, generation: 8, original_image: "old",
        rollback_image: Some("old"), immutable_target: true };
    let current = image_target_read("op", 7, 8, saved);
    let changed = image_target_read("op", 9, 8, saved);
    let missing = image_target_read("op", 7, 8, ImageTargetRead { rollback_image: None, ..saved });
    let ghost exact = accepted ==> target.operation@ == operation@ && target.origin == origin
        && target.generation == generation && target.immutable_target
        && (target.rollback_image matches Some(image) && target.original_image@ == image@);
    assert(exact && current && !changed && !missing); // checks image_target_read_result with image_update_client::check_image_target_read in fenced_timeout::image_update::target_read_keeps_the_original_fence_and_image
}

pub fn check_stored_anchor(target: u64, generation: u64, deadline: i64) {
    let valid = stored_anchor(target, generation, deadline);
    let received = stored_anchor(8, 9, 1);
    let expired = stored_anchor(8, 9, 0);
    let overflow = stored_anchor(u64::MAX, 0, 1);
    assert((valid <==> generation as int == target as int + 1 && deadline > 0) && received && !expired && !overflow); // checks stored_anchor_result with image_update_client::check_stored_anchor in fenced_timeout::image_update::anchor_replay_uses_the_first_absolute_deadline
}

pub fn check_closed_target(closed: Option<TransitionPin<'_>>, recorded: Option<TransitionPin<'_>>) {
    let retained = closed_target(closed, recorded);
    let saved = TransitionPin { operation: "op", runtime: "rt", generation: 7,
        action: RuntimeTransitionAction::Resume, uid: "uid", version: "1" };
    let missing = closed_target(Some(saved), None);
    let absent = closed_target(None, None);
    let current = closed_target(Some(saved), Some(saved));
    let drift = closed_target(Some(saved), Some(TransitionPin { version: "2", ..saved }));
    proof { reveal_strlit("1"); reveal_strlit("2"); }
    let ghost exact = retained <==> match (closed, recorded) {
        (Some(left), Some(right)) => same_transition_fields(left, right),
        (None, None) => closed is None && recorded is None,
        _ => closed is None && recorded is None,
    };
    assert(exact && current && absent && !missing && !drift); // checks closed_target_result with image_update_client::check_closed_target in fenced_timeout::image_update::closed_launch_must_match_its_recorded_transition
}

pub fn check_reserve_anchor(stored: Option<(u64, bool)>, proposed: u64) {
    let plan = reserve_anchor(stored, proposed);
    let inserted = reserve_anchor(None, 31u64);
    let held = reserve_anchor(Some((17u64, true)), 31u64);
    let conflict = reserve_anchor(Some((17u64, false)), 31u64);
    let ghost exact = (plan matches ReserveAnchor::Replay(value) ==> (stored matches Some((saved, same)) && saved == value && same))
        && (plan matches ReserveAnchor::Insert(value) ==> stored is None && value == proposed);
    assert(exact && (inserted matches ReserveAnchor::Insert(31)) && (held matches ReserveAnchor::Replay(17)) && conflict is Refuse); // checks reserve_anchor_result with image_update_client::check_reserve_anchor in fenced_timeout::image_update::anchor_replay_uses_the_first_absolute_deadline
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
    let launch = TransitionPin { operation: "op", runtime: "rt", generation: 7,
        action: RuntimeTransitionAction::Resume, uid: "uid", version: "1" };
    let closed = AnchorReservation { closed_launch: Some(launch), ..leg };
    let drift = AnchorReservation { closed_launch: Some(TransitionPin { version: "2", ..launch }), ..leg };
    let same_launch = anchor_reservation(closed, Some(closed));
    let changed_launch = anchor_reservation(closed, Some(drift));
    proof { reveal_strlit("1"); reveal_strlit("2"); }
    let ghost safe = retained ==> (observed matches Some(readback)
        && readback.deadline == expected.deadline && readback.generation == expected.generation
        && readback.target.origin == expected.target.origin
        && readback.target.operation@ == expected.target.operation@
        && readback.target.runtime@ == expected.target.runtime@
        && readback.target.target_generation == expected.target.target_generation
        && readback.suspended_generation == expected.suspended_generation
        && ((readback.closed_launch is None && expected.closed_launch is None)
            || (readback.closed_launch matches Some(a) && expected.closed_launch matches Some(b) && same_transition_fields(a, b))));
    assert(safe && same && !changed && !absent && same_launch && !changed_launch); // checks anchor_reservation_result with image_update_client::check_anchor_reservation in fenced_timeout::image_update::anchor_recheck_rejects_a_changed_reservation
}

pub fn check_image_terminal_parent(
    current: ImageTerminalParent<'_>, next: ImageTerminalParent<'_>, same_home: bool, receipt_valid: bool,
) {
    let valid = image_terminal_parent(current, next, same_home, receipt_valid);
    let exact = ImageTerminalParent { sandbox: "sandbox", owner: "owner", revision: 7 };
    let proposal = ImageTerminalParent { revision: 8, ..exact };
    let accepted = image_terminal_parent(exact, proposal, true, true);
    let moved = image_terminal_parent(exact, proposal, false, true);
    let stale = image_terminal_parent(exact, exact, true, true);
    let ghost bound = valid <==> receipt_valid && same_home && current.sandbox@ == next.sandbox@
        && current.owner@ == next.owner@ && next.revision as int == current.revision as int + 1;
    assert(bound && accepted && !moved && !stale); // checks image_terminal_parent_result with image_update_client::check_image_terminal_parent in fenced_timeout::image_update::terminal_publication_requires_the_exact_parent
}

pub fn check_image_terminal_write(
    leg: ImageTerminalLeg<'_>, retained: Option<PublishedBinding<'_>>, high_water: u64, followup: bool,
) {
    let ghost source = leg;
    let write = image_terminal_write(leg, retained, high_water, followup);
    let ghost selected = write;
    let binding = PublishedBinding { runtime: "runtime", image: "old", generation: Some(7), boot: None, bound_at: "at" };
    let paused = image_terminal_write(ImageTerminalLeg::Paused {
        generation: 9, deadline: 5000, original: "old", runtime: "runtime",
        dispatch_present: false, running: false,
    }, Some(binding), 9, false);
    let restored = image_terminal_write(ImageTerminalLeg::Restored { generation: 9, deadline: 5000, original: "old" },
        Some(binding), 9, false);
    let refused = image_terminal_write(ImageTerminalLeg::Target { generation: 8, image: "new" }, None, 7, false);
    let ghost parked = paused;
    let ghost active = restored;
    let ghost exact = selected matches Some(saved) ==> !followup && saved.generation == high_water
        && match source {
            ImageTerminalLeg::Target { generation, image } => generation == saved.generation
                && image@ == saved.image@ && saved.rollback_deadline is None && saved.anchor_deadline is None,
            ImageTerminalLeg::Restored { generation, deadline, original } => generation == saved.generation
                && original@ == saved.image@ && saved.rollback_deadline == Some(deadline) && saved.anchor_deadline == Some(deadline),
            ImageTerminalLeg::Paused { generation, deadline, original, runtime, dispatch_present, running } =>
                generation == saved.generation && original@ == saved.image@ && saved.rollback_deadline == Some(deadline)
                && saved.anchor_deadline is None && !dispatch_present && !running
                && (retained matches Some(binding) && binding.runtime@ == runtime@ && binding.image@ == original@),
        };
    assert(exact && (parked matches Some(result) && result.generation == 9 && result.rollback_deadline == Some(5000) && result.anchor_deadline is None) && (active matches Some(result) && result.generation == 9 && result.rollback_deadline == Some(5000) && result.anchor_deadline == Some(5000)) && refused is None); // checks image_terminal_write_result with image_update_client::check_image_terminal_write in fenced_timeout::image_update::only_restoration_uses_the_anchor_deadline_as_a_write_guard
}

pub fn check_image_publication(rollback: bool, status: SandboxStatus) {
    let selected = image_publication(rollback, status);
    let forward = image_publication(false, SandboxStatus::Active);
    let restored = image_publication(true, SandboxStatus::Active);
    let paused = image_publication(true, SandboxStatus::Paused);
    let refused = image_publication(false, SandboxStatus::Paused);
    assert((selected is None <==> !(status is Active || rollback && status is Paused)) && (forward matches Some(ImagePublication::Target)) && (restored matches Some(ImagePublication::Restored)) && (paused matches Some(ImagePublication::Paused)) && refused is None); // checks image_publication_result with image_update_client::check_image_publication in fenced_timeout::image_update::only_rollback_can_publish_paused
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
        && (bound.boot matches Some(boot) && boot@ == requested.boot@) && bound.generation == Some(generation)
        && requested.generation == generation);
    assert(safe && exact && !stale); // checks active_image_binding_result with image_update_client::check_active_image_binding in fenced_timeout::image_update::publication_requires_the_dispatched_receiver
}

pub fn check_memory_image_binding(
    evidence: MemoryImageEvidence<'_>, binding: PublishedBinding<'_>, attached: Option<PublishedBinding<'_>>,
) {
    let ghost retained = binding;
    let plan = memory_image_binding(evidence, binding, attached);
    let allowed = MemoryImageEvidence {
        target: "new", source_generation: 7, high_water: 7, original: Some("old"), rollback_image: Some("old"),
        at: "at", resume_pause: false, needs_credential: false, quiescent: true, unpublished: false,
        valid_binding: true, retained_transition: false, provisioning: false,
    };
    let runtime = PublishedBinding { runtime: "rt", generation: Some(8), boot: Some("boot"), image: "new", bound_at: "at" };
    let bound_now = memory_image_binding(allowed, runtime, None);
    let hold = memory_image_binding(MemoryImageEvidence { high_water: 8, ..allowed }, runtime, Some(runtime));
    let missing = memory_image_binding(allowed, PublishedBinding { boot: None, ..runtime }, None);
    let busy = memory_image_binding(MemoryImageEvidence { provisioning: true, ..allowed }, runtime, None);
    let ghost safe = (!(plan is Refuse) ==> retained.image@ == evidence.target@
        && (retained.generation matches Some(gen) && gen > evidence.source_generation)
        && retained.boot is Some && evidence.rollback_image is Some && !evidence.resume_pause
        && !evidence.needs_credential && evidence.quiescent && !evidence.unpublished && evidence.valid_binding)
        && (plan matches MemoryImageWrite::Bind(gen) ==> retained.generation == Some(gen)
            && gen as int == evidence.high_water as int + 1
            && (evidence.original matches Some(old) && evidence.rollback_image matches Some(rollback) && old@ == rollback@)
            && retained.bound_at@ == evidence.at@ && !evidence.retained_transition && !evidence.provisioning)
        && (plan is Retain ==> (attached matches Some(current)
            && current.runtime@ == retained.runtime@ && current.image@ == retained.image@
            && current.bound_at@ == retained.bound_at@ && current.generation == retained.generation
            && (current.boot matches Some(a) && retained.boot matches Some(b) && a@ == b@))
            && retained.generation == Some(evidence.high_water));
    assert(safe && (bound_now matches MemoryImageWrite::Bind(8)) && hold is Retain && missing is Refuse && busy is Refuse); // checks memory_image_binding_result with image_update_client::check_memory_image_binding in fenced_timeout::image_update::memory_publication_requires_the_pinned_generation
}

pub fn check_dispatch_receiver(
    expected: DispatchIdentity<'_>, observed: DispatchIdentity<'_>, original: Option<&str>, boot: &str, valid: bool,
) {
    let accepted = dispatch_receiver(expected, observed, original, boot, valid);
    let receiver = DispatchIdentity { runtime: "rt", sandbox: "sandbox", generation: 8, home: "home" };
    let repeated = dispatch_receiver(receiver, receiver, Some("11111111111111111111111111111111"),
        "11111111111111111111111111111111", true);
    let short = dispatch_receiver(receiver, receiver, None, "1", true);
    let drift = dispatch_receiver(receiver, DispatchIdentity { generation: 9, ..receiver },
        None, "11111111111111111111111111111111", true);
    proof {
        reveal_strlit("11111111111111111111111111111111");
        reveal_strlit("1");
    }
    let ghost authorized = accepted <==> valid && expected.runtime@ == observed.runtime@
        && expected.sandbox@ == observed.sandbox@ && expected.home@ == observed.home@
        && expected.generation == observed.generation
        && !(original matches Some(previous) && previous@ == boot@)
        && boot.spec_bytes().len() == 32
        && (forall |i: int| 0 <= i < boot.spec_bytes().len()
            ==> 48 <= #[trigger] boot.spec_bytes()[i] <= 57 || 97 <= boot.spec_bytes()[i] <= 102);
    assert(authorized && !repeated && !short && !drift); // checks dispatch_receiver_result with image_update_client::check_dispatch_receiver in fenced_timeout::image_update::dispatch_binds_the_actual_receiver_and_fresh_boot
}

pub fn check_dispatch_predecessor(
    phase: OpExecPhase, current: bool, boot: &str, previous: Option<Option<(bool, &str)>>,
) {
    let check = dispatch_predecessor(phase, current, boot, previous);
    let forward = dispatch_predecessor(OpExecPhase::Executing, true, "boot", None);
    let read = dispatch_predecessor(OpExecPhase::FencingRollback, true, "boot", None);
    let absent = dispatch_predecessor(OpExecPhase::FencingRollback, true, "boot", Some(None));
    let repeated = dispatch_predecessor(OpExecPhase::FencingRollback, true, "boot", Some(Some((true, "boot"))));
    let refused = dispatch_predecessor(OpExecPhase::FencingRollback, false, "boot", None);
    let ghost exact = (check is ReadTarget <==> current && phase is FencingRollback && previous is None)
        && (check is Accept ==> current && (phase is Executing || previous == Some(None)
            || (previous matches Some(Some((valid, prior))) && valid && prior@ != boot@)));
    assert(exact && forward is Accept && read is ReadTarget && absent is Accept && repeated is Refuse && refused is Refuse); // checks dispatch_predecessor_result with image_update_client::check_dispatch_predecessor in fenced_timeout::image_update::dispatch_binds_the_actual_receiver_and_fresh_boot
}

pub fn check_dispatch_write(proposed: &u64, observed: Option<bool>) {
    let plan = dispatch_write(proposed, observed);
    let value = 71u64;
    let insert = dispatch_write(&value, None);
    let replay = dispatch_write(&value, Some(true));
    let refused = dispatch_write(&value, Some(false));
    let ghost chosen = insert;
    let ghost exact = (plan is CheckDeadline <==> (observed matches Some(same) && same))
        && (plan is Superseded <==> (observed matches Some(same) && !same))
        && (plan matches DispatchWrite::Insert(batch) ==> observed is None && batch == proposed);
    assert(exact && (chosen matches DispatchWrite::Insert(batch) && *batch == 71) && replay is CheckDeadline && refused is Superseded); // checks dispatch_write_result with image_update_client::check_dispatch_write in fenced_timeout::image_update::dispatch_replays_only_the_complete_stored_batch
}

pub fn check_unlaunched_image_source(phase: OpExecPhase, evidence: UnlaunchedEvidence) {
    let allowed = unlaunched_image_source(phase, evidence);
    let launch = UnlaunchedEvidence { target_launch: true, target_dispatch: false, closed_launch: false };
    let denied = unlaunched_image_source(OpExecPhase::FencingRollback, launch);
    let closed = unlaunched_image_source(OpExecPhase::FencingRollback,
        UnlaunchedEvidence { closed_launch: true, ..launch });
    let before = unlaunched_image_source(OpExecPhase::Executing, launch);
    let ghost exact = allowed <==> phase is Executing
        || evidence.closed_launch || (!evidence.target_dispatch && !evidence.target_launch);
    assert(exact && !denied && closed && before); // checks unlaunched_image_source_result with image_update_client::check_unlaunched_image_source in fenced_timeout::image_update::rollback_probe_requires_the_closed_launch
}

pub fn check_image_participant(owner: &str, sandbox: &str, agent: ImageParticipant<'_>) {
    let allowed = image_participant(owner, sandbox, agent);
    let paused = ImageParticipant { owner: "owner", sandbox: "sandbox", status: AgentStatus::Paused,
        active_turn: false, turn_timeout: false };
    let accepted = image_participant("owner", "sandbox", paused);
    let changed = image_participant("owner", "sandbox", ImageParticipant { turn_timeout: true, ..paused });
    let active = image_participant("owner", "sandbox", ImageParticipant { active_turn: true, ..paused });
    let ghost exact = allowed <==> agent.status is Paused && agent.owner@ == owner@ && agent.sandbox@ == sandbox@
        && !agent.turn_timeout && !agent.active_turn;
    assert(exact && accepted && !changed && !active); // checks image_participant_result with image_update_client::check_image_participant in fenced_timeout::image_update::only_idle_paused_agents_with_their_ready_worktrees_reopen
}

pub fn check_image_worktree(status: WorktreeStatus, assigned: Option<&str>, agent: &str) {
    let allowed = image_worktree(status, assigned, agent);
    let ready = image_worktree(WorktreeStatus::Ready, Some("agent"), "agent");
    let missing = image_worktree(WorktreeStatus::Ready, None, "agent");
    let removed = image_worktree(WorktreeStatus::Removed, Some("agent"), "agent");
    let ghost exact = allowed <==> status is Ready && (assigned matches Some(id) && agent@ == id@);
    assert(exact && ready && !missing && !removed); // checks image_worktree_result with image_update_client::check_image_worktree in fenced_timeout::image_update::only_idle_paused_agents_with_their_ready_worktrees_reopen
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
    assert((eligible <==> ready && !pending && !(original matches Some(prev) && prev@ == boot@)) && fresh && !repeated); // checks image_boot_ready_result with image_update_client::check_image_boot_ready in fenced_timeout::image_update::boot_requires_install_restore_and_fresh_identity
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
