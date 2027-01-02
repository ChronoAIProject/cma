use cma_operation_runner::fenced_timeout::{Confirmed, PhaseBError, RollbackCause};
use cma_operation_runner::fenced_timeout::image_update_rules::{anchor_after_attempt, anchor_budget_ms, anchor_park_source, park_decision, AnchorNext, AnchorPark, ParkDecision, original_stop, start_target, target_stop, OriginalStop, StartTarget, TargetStop};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;
use cma_operation_runner::receiver::{ReceiverIdentity, ReceiverQuiescence};
use cma_sandbox_contract::runtime::RuntimeTransitionAction;
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus, WorktreeStatus};
use cma_operation_runner::fenced_timeout::image_update_rules::{
    anchor_deadline_ms, image_finality, image_leg, ImageIdentity, ImageLeg,
    image_reopen_receipt, image_recovery_outcome, ImageRecoveryError,
    image_quiescence_required, image_recovery_claim, image_recovery_source, image_recovery_fence,
    ImageRecoveryClaim, ImageRecoverySource, ImageRecoveryRead, ImageRecoveryStep,
    image_update_event, ImageUpdateEvent,
    permit_source, refresh_guard, reuse_permit, ImagePermitKind, LaterEffects, PermitSource, RefreshGuard,
    permit_generation, PermitAnchorGenerations,
    exact_permit, permit_transition, launch_source, LaunchSource, PermitPin, TransitionBinding,
    TransitionPin,
    permit_write, PermitWrite, anchor_reservation, AnchorReservation,
    plan_permit_change, PermitEntry, PermitRevision, PermitChange,
    original_provider_generation, OriginalProvider, validate_image_permit, PermitAuthority, PermitValidation,
    confirmed_image_permit, original_suspend, prepared_image_permit, unpublished_suspend,
    confirmed_image_write, image_effect_failure, ImageEffectFailure, ImageEffectDecision,
    OriginalSuspend, PreparedImagePermit, UnpublishedSuspend,
    prepared_predecessor, stopped_home, stopped_provider, unpublished_source, StoppedProvider, UnpublishedSource,
    unpublished_continuation, UnpublishedPermit, UnpublishedStep,
    image_terminal_parent, image_terminal_write, ImageTerminalParent, ImageTerminalLeg,
    image_target_read, stored_anchor, closed_target, reserve_anchor, ImageTargetRead, ReserveAnchor,
    dispatch_receiver, dispatch_predecessor, dispatch_write, DispatchIdentity, DispatchCheck, DispatchWrite,
    dispatch_replay, image_participant_row,
    image_participant, image_worktree, unlaunched_image_source, ImageParticipant, UnlaunchedEvidence,
    image_attachment, ImageAttachmentTarget, ImageAttachmentAgent, ImageAttachmentProof,
    image_publication_material, ImagePublicationCredential, ImageCredentialRead, ImageCredentialStep,
    image_publication_roster, image_child_write, ImageChildWrite,
    inspect_image_predecessor, image_permit_request, ImagePermitRequest,
    image_terminal_stage, paused_image_source, ImageTerminalStage,
    image_terminal_replay, ImageTerminalReplay,
    image_rollback_failure, image_rollback_marker, image_failure_write, ImageRollbackMarker,
    image_permit_stage, image_publication_scope, ImagePermitStage,
    image_publication, ImagePublication, active_image_binding, PublishedBinding, ReopenBinding,
    memory_image_binding, MemoryImageEvidence, MemoryImageWrite,
    memory_image_publication, MemoryImageRead, MemoryImageStep,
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

pub fn check_image_reopen_receipt(leg: Option<ImageLeg>, rollback: bool) {
    let ghost supplied = leg;
    let allowed = image_reopen_receipt(leg, rollback);
    let forward = image_reopen_receipt(Some(ImageLeg::Target), false);
    let stale = image_reopen_receipt(Some(ImageLeg::Target), true);
    let restored = image_reopen_receipt(Some(ImageLeg::Anchor), true);
    let premature = image_reopen_receipt(Some(ImageLeg::Anchor), false);
    let other = image_reopen_receipt(None, false);
    let ghost valid = match supplied {
        None => !allowed,
        Some(ImageLeg::Anchor) => allowed == rollback,
        Some(ImageLeg::Target) => allowed != rollback,
    };
    assert(valid && forward && !stale && restored && !premature && !other); // checks image_reopen_receipt_result with image_update_client::check_image_reopen_receipt in fenced_timeout::image_update::only_an_image_update_owns_the_two_legs
}

pub fn check_image_recovery_outcome(observed: Result<Option<u64>, PhaseBError<u64, u64>>) {
    let ghost supplied = observed;
    let result = image_recovery_outcome(observed);
    let receipt = image_recovery_outcome::<u64, u64, u64>(Ok(Some(17)));
    let lost = image_recovery_outcome::<u64, u64, u64>(Err(PhaseBError::CustodyLost));
    let retry = image_recovery_outcome::<u64, u64, u64>(Err(PhaseBError::RetryAfter(7)));
    let unverified = image_recovery_outcome::<u64, u64, u64>(Err(PhaseBError::RetainedRuntimeUnverified));
    let refused = image_recovery_outcome::<u64, u64, u64>(Err(PhaseBError::Fatal));
    let ghost exact = match supplied {
        Ok(value) => result == Ok(value),
        Err(error) => (result == Ok(None) <==> error is CustodyLost || error is RetryAfter || error is RetryNativeHomeAt)
            && (result == Err(ImageRecoveryError::Unverified) <==> error is RetainedRuntimeUnverified)
            && (result == Err(ImageRecoveryError::FinalityRequired) <==> error is Fatal || error is CreateCredentialExpiry),
    };
    assert(exact && receipt == Ok(Some(17)) && lost == Ok(None) && retry == Ok(None) && unverified == Err(ImageRecoveryError::Unverified) && refused == Err(ImageRecoveryError::FinalityRequired)); // checks image_recovery_outcome_result with image_update_client::check_image_recovery_outcome in fenced_timeout::image_update::rollback_preserves_receipt_and_distinguishes_unverified_runtime
}

pub fn check_image_quiescence_required(observed: Option<bool>) {
    let required = image_quiescence_required(observed);
    let ordinary = image_quiescence_required(None);
    let missing = image_quiescence_required(Some(false));
    let present = image_quiescence_required(Some(true));
    assert((required <==> (observed matches Some(receipt) && !receipt)) && !ordinary && missing && !present); // checks image_quiescence_required_result with image_update_client::check_image_quiescence_required in fenced_timeout::image_update::unpublished_recovery_needs_the_exact_allocation_and_home
}

pub fn check_image_recovery_claim(kind: MajorOpKind, sandbox: &str, target: ReceiverQuiescence<'_>) {
    let claim = image_recovery_claim(kind, sandbox, target);
    let allocation = ReceiverQuiescence::Allocation { id: "sandbox", claim: Some(("uid", "v1")), controller: None };
    let original = image_recovery_claim(MajorOpKind::UpdateSandboxImage, "sandbox", allocation);
    let launched = image_recovery_claim(MajorOpKind::UpdateSandboxImage, "sandbox", ReceiverQuiescence::Allocation {
        id: "sandbox", claim: Some(("uid", "v1")), controller: Some(("controller", "v2")) });
    let bound = image_recovery_claim(MajorOpKind::UpdateSandboxImage, "sandbox", ReceiverQuiescence::RetainedRuntime(
        ReceiverIdentity { runtime: "rt", boot: "boot", home: "home" }));
    let ghost eligible = target matches ReceiverQuiescence::Allocation { id, claim: original, controller }
        && kind is UpdateSandboxImage && id@ == sandbox@ && original is Some && controller is None;
    let ghost exact = claim is Some ==> (target matches ReceiverQuiescence::Allocation { claim: supplied, .. }
        && claim == supplied);
    assert((claim is Some <==> eligible) && exact && original == Some(("uid", "v1")) && launched is None && bound is None); // checks image_recovery_claim_result with image_update_client::check_image_recovery_claim in fenced_timeout::image_update::unpublished_recovery_needs_the_exact_allocation_and_home
}

pub fn check_image_recovery_source(
    operation: &str, claim: (&str, &str), source: ImageRecoverySource<'_>, read: ImageRecoveryRead<'_>,
) {
    let ghost observed = read;
    let step = image_recovery_source(operation, claim, source, read);
    let retained = ImageRecoveryClaim { uid: "uid", name: "claim", sandbox_name: Some("sandbox") };
    let saved = ImageRecoverySource { operation: "op", validated: true, running: false, original: true,
        retained, version: "v1", receipt: retained, same_request: true, home: "home" };
    proof { reveal_strlit("uid"); reveal_strlit("v1"); reveal_strlit("home"); reveal_strlit("other"); }
    let first = image_recovery_source("op", ("uid", "v1"), saved, ImageRecoveryRead::Pending);
    let exact = image_recovery_source("op", ("uid", "v1"), saved, ImageRecoveryRead::Observed(Some("home")));
    let changed = image_recovery_source("op", ("uid", "v1"), saved, ImageRecoveryRead::Observed(Some("other")));
    let missing = image_recovery_source("op", ("uid", "v1"), saved, ImageRecoveryRead::Observed(None));
    let foreign = image_recovery_source("op", ("uid", "v1"), ImageRecoverySource {
        receipt: ImageRecoveryClaim { sandbox_name: None, ..retained }, ..saved }, ImageRecoveryRead::Pending);
    let ghost safe = !(step is Refuse) ==> source.validated && source.original && !source.running
        && source.operation@ == operation@ && source.retained.uid@ == claim.0@ && source.version@ == claim.1@
        && claim.0@.len() > 0 && claim.1@.len() > 0 && source.retained.uid@ == source.receipt.uid@
        && source.same_request && source.retained.name@ == source.receipt.name@
        && ((source.retained.sandbox_name is None && source.receipt.sandbox_name is None)
            || (source.retained.sandbox_name matches Some(a) && source.receipt.sandbox_name matches Some(b) && a@ == b@));
    let ghost home = (step is ReadHome ==> observed is Pending)
        && (step is Admit ==> (observed matches ImageRecoveryRead::Observed(Some(home)) && home@ == source.home@));
    assert(safe && home && first is ReadHome && exact is Admit && changed is Refuse && missing is Refuse && foreign is Refuse); // checks image_recovery_source_result with image_update_client::check_image_recovery_source in fenced_timeout::image_update::unpublished_recovery_needs_the_exact_allocation_and_home
}

pub fn check_image_recovery_fence(
    kind: MajorOpKind, phase: OpExecPhase, sandbox: &str, parent: &str, origin: u64, observed: Option<u64>,
) {
    let allowed = image_recovery_fence(kind, phase, sandbox, parent, origin, observed);
    let current = image_recovery_fence(MajorOpKind::UpdateSandboxImage, OpExecPhase::Executing, "sb", "sb", 7, Some(7));
    let stale = image_recovery_fence(MajorOpKind::UpdateSandboxImage, OpExecPhase::Executing, "sb", "sb", 7, Some(8));
    let rollback = image_recovery_fence(MajorOpKind::UpdateSandboxImage, OpExecPhase::FencingRollback, "sb", "sb", 7, Some(7));
    let absent = image_recovery_fence(MajorOpKind::UpdateSandboxImage, OpExecPhase::Executing, "sb", "sb", 7, None);
    assert((allowed <==> kind is UpdateSandboxImage && phase is Executing && sandbox@ == parent@ && observed == Some(origin)) && current && !stale && !rollback && !absent); // checks image_recovery_fence_result with image_update_client::check_image_recovery_fence in fenced_timeout::image_update::unpublished_recovery_needs_the_exact_allocation_and_home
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
    let stopped = permit_transition(
        TransitionBinding { operation: "op", runtime: "rt", generation: 7,
            action: RuntimeTransitionAction::Suspend, uid: "uid" },
        TransitionPin { operation: "op", runtime: "rt", generation: 7,
            action: RuntimeTransitionAction::Suspend, uid: "uid", version: "1" }, None::<u64>,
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
    let ghost valid = binding.uid@ == permit.uid@ && binding.operation@ == permit.operation@
        && binding.runtime@ == permit.runtime@ && binding.generation == permit.generation
        && permit.version@.len() > 0 && permit.action == binding.action
        && (source is Some <==> binding.action is Resume);
    let ghost accepted = (valid ==> result == Ok(source))
        && (result matches Ok(pin) ==> valid && pin == source);
    let ghost refused = result is Err <==> !valid;
    let ghost launched = launch matches Ok(Some(19));
    let ghost suspended = stopped matches Ok(None);
    assert(accepted && refused && launched && suspended && missing_version is Err && missing_source is Err); // checks permit_transition_result with image_update_client::check_permit_transition in fenced_timeout::image_update::transition_must_name_its_exact_launch_or_stop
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

pub fn check_confirmed_image_write(observed: Confirmed<Option<u64>>) {
    let permit = confirmed_image_write(observed);
    let written = confirmed_image_write(Confirmed::Applied(Some(17u64)));
    let replay = confirmed_image_write(Confirmed::Replayed(Some(19u64)));
    let stale = confirmed_image_write(Confirmed::<Option<u64>>::StaleFence);
    let absent = confirmed_image_write(Confirmed::Applied(None::<u64>));
    let ghost exact = match observed {
        Confirmed::Applied(value) | Confirmed::Replayed(value) => permit == value,
        _ => permit is None,
    };
    assert(exact && written == Some(17) && replay == Some(19) && stale is None && absent is None); // checks confirmed_image_write_result with image_update_client::check_confirmed_image_write in fenced_timeout::image_update::confirmed_permit_keeps_absence_distinct_from_stale_custody
}

pub fn check_image_effect_failure(error: ImageEffectFailure, unpublished: bool) {
    let decision = image_effect_failure(error, unpublished);
    let stale = image_effect_failure(ImageEffectFailure::StaleFence, true);
    let conflict = image_effect_failure(ImageEffectFailure::Conflict, false);
    let unavailable = image_effect_failure(ImageEffectFailure::Unavailable, false);
    let refused = image_effect_failure(ImageEffectFailure::Refused, false);
    let delayed = image_effect_failure(ImageEffectFailure::Refused, true);
    let ghost exact = (decision is CustodyLost <==> error is Conflict || error is NotFound || error is StaleFence)
        && (decision is Fatal <==> error is Refused && !unpublished)
        && (decision matches ImageEffectDecision::RetryAfterSeconds(seconds) ==> seconds == 1
            && (error is Unavailable || error is Refused && unpublished));
    assert(exact && stale is CustodyLost && conflict is CustodyLost && refused is Fatal && (unavailable matches ImageEffectDecision::RetryAfterSeconds(1)) && (delayed matches ImageEffectDecision::RetryAfterSeconds(1))); // checks image_effect_failure_result with image_update_client::check_image_effect_failure in fenced_timeout::image_update::image_effect_failure_distinguishes_custody_refusal_and_retry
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
    assert(retained && (applied matches Ok(Some(17))) && (absent matches Ok(None)) && stale is Err && displaced is Err); // checks confirmed_image_permit_result with image_update_client::check_confirmed_image_permit in fenced_timeout::image_update::confirmed_permit_keeps_absence_distinct_from_stale_custody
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

pub fn check_image_permit_stage(staged: Result<Confirmed<Option<u64>>, u64>) {
    let plan = image_permit_stage(staged);
    let stored = image_permit_stage(Ok::<_, u64>(Confirmed::Applied(Some(17u64))));
    let absent = image_permit_stage(Ok::<_, u64>(Confirmed::Applied(None::<u64>)));
    let replay = image_permit_stage(Ok::<_, u64>(Confirmed::Replayed(Some(19u64))));
    let error = image_permit_stage(Err::<Confirmed<Option<u64>>, _>(41u64));
    let ghost decision = plan;
    let ghost applied = stored;
    let ghost without_permit = absent;
    let ghost existing = replay;
    let ghost failure = error;
    let ghost exact = (decision is Commit <==> (staged matches Ok(Confirmed::Applied(Some(_)))))
        && (decision matches ImagePermitStage::Commit(value) ==> staged == Ok(Confirmed::Applied(Some(value))))
        && (decision matches ImagePermitStage::Abort(kept) ==> kept == staged);
    assert(exact && (applied matches ImagePermitStage::Commit(17)) && (without_permit matches ImagePermitStage::Abort(Ok(Confirmed::Applied(None)))) && (existing matches ImagePermitStage::Abort(Ok(Confirmed::Replayed(Some(19))))) && (failure matches ImagePermitStage::Abort(Err(41)))); // checks image_permit_stage_result with image_update_client::check_image_permit_stage in fenced_timeout::image_update::only_the_applied_terminal_write_can_commit
}

pub fn check_image_publication_scope(kind: MajorOpKind, phase: OpExecPhase, rollback: bool) {
    let allowed = image_publication_scope(kind, phase, rollback);
    let target = image_publication_scope(MajorOpKind::UpdateSandboxImage, OpExecPhase::Executing, false);
    let anchor = image_publication_scope(MajorOpKind::UpdateSandboxImage, OpExecPhase::FencingRollback, true);
    let premature = image_publication_scope(MajorOpKind::UpdateSandboxImage, OpExecPhase::Executing, true);
    let late = image_publication_scope(MajorOpKind::UpdateSandboxImage, OpExecPhase::FencingRollback, false);
    let other = image_publication_scope(MajorOpKind::ReviveSandbox, OpExecPhase::Executing, false);
    assert((allowed <==> kind is UpdateSandboxImage && (rollback <==> phase is FencingRollback)) && target && anchor && !premature && !late && !other); // checks image_publication_scope_result with image_update_client::check_image_publication_scope in fenced_timeout::image_update::only_rollback_can_publish_paused
}

pub fn check_image_rollback_failure(cause: RollbackCause) {
    let failure = image_rollback_failure(cause);
    let deadline = image_rollback_failure(RollbackCause::Deadline);
    let refused = image_rollback_failure(RollbackCause::EffectRefused);
    let expired = image_rollback_failure(RollbackCause::CreateCredentialExpiry);
    let ghost exact = match cause {
        RollbackCause::Deadline => failure.class == "runtime_update_failed"
            && failure.detail == "the runtime image update timed out",
        RollbackCause::EffectRefused | RollbackCause::CreateCredentialExpiry =>
            failure.class == "terminal_validation" && failure.detail == "the runtime image update was refused",
    };
    assert(exact && deadline.class == "runtime_update_failed" && deadline.detail == "the runtime image update timed out" && refused.class == "terminal_validation" && refused.detail == "the runtime image update was refused" && expired.class == refused.class && expired.detail == refused.detail); // checks image_rollback_failure_result with image_update_client::check_image_rollback_failure in fenced_timeout::image_update::rollback_receipts_preserve_the_original_failure
}

pub fn check_image_rollback_marker(phase: OpExecPhase, existing: Option<u64>) {
    let marker = image_rollback_marker(phase, existing);
    let replay = image_rollback_marker(OpExecPhase::FencingRollback, Some(17u64));
    let prior = image_rollback_marker(OpExecPhase::Executing, Some(17u64));
    let legacy = image_rollback_marker(OpExecPhase::FencingRollback, None::<u64>);
    let fresh = image_rollback_marker(OpExecPhase::Executing, None::<u64>);
    let ghost exact = (marker is Keep <==> phase is FencingRollback && existing is Some)
        && (marker matches ImageRollbackMarker::Record(value) ==> phase is Executing && existing == Some(value))
        && (marker is RecordCause <==> existing is None);
    assert(exact && replay is Keep && (prior matches ImageRollbackMarker::Record(17)) && legacy is RecordCause && fresh is RecordCause); // checks image_rollback_marker_result with image_update_client::check_image_rollback_marker in fenced_timeout::image_update::rollback_receipts_preserve_the_original_failure
}

pub fn check_image_failure_write(
    target: &str, request: &str, started: bool, completed: bool, failed: bool, at: &str, restored: &str,
) {
    let write = image_failure_write(target, request, started, completed, failed, at, restored);
    let fresh = image_failure_write("new", "new", true, false, false, "time", "old");
    let missing = image_failure_write("new", "new", false, false, false, "time", "old");
    let done = image_failure_write("new", "new", true, true, false, "time", "old");
    let prior = image_failure_write("new", "new", true, false, true, "time", "old");
    let other = image_failure_write("new", "old", true, false, false, "time", "old");
    let ghost decision = write;
    let ghost accepted = fresh;
    proof { reveal_strlit("new"); reveal_strlit("old"); }
    let ghost exact = (decision is None <==> !started || completed || failed || target@ != request@)
        && (decision matches Some(saved) ==> saved.failed_at == at && saved.observed_image == restored);
    assert(exact && (accepted matches Some(saved) && saved.failed_at == "time" && saved.observed_image == "old") && missing is None && done is None && prior is None && other is None); // checks image_failure_write_result with image_update_client::check_image_failure_write in fenced_timeout::image_update::rollback_receipts_preserve_the_original_failure
}

pub fn check_image_terminal_replay(reason: ImageTerminalReplay, found: bool) {
    let result = image_terminal_replay(reason, found);
    let successor = image_terminal_replay(ImageTerminalReplay::Displaced, true);
    let moved = image_terminal_replay(ImageTerminalReplay::Displaced, false);
    let settled = image_terminal_replay(ImageTerminalReplay::NoStagedRow, true);
    let missing = image_terminal_replay(ImageTerminalReplay::NoStagedRow, false);
    let ghost exact = (result is Replayed <==> found)
        && (!found ==> (result is StaleFence <==> reason is Displaced))
        && (!found ==> (result is Superseded <==> reason is NoStagedRow));
    assert(exact && successor is Replayed && moved is StaleFence && settled is Replayed && missing is Superseded); // checks image_terminal_replay_result with image_update_client::check_image_terminal_replay in fenced_timeout::image_update::only_the_applied_terminal_write_can_commit
}

pub fn check_image_terminal_stage(staged: Result<(Confirmed<()>, Option<u64>), u64>) {
    let stage = image_terminal_stage(staged);
    let valid = image_terminal_stage(Ok::<_,u64>((Confirmed::Applied(()), Some(17u64))));
    let replayed = image_terminal_stage(Ok::<_,u64>((Confirmed::Replayed(()), Some(19u64))));
    let missing = image_terminal_stage(Ok::<_,u64>((Confirmed::Applied(()), None::<u64>)));
    let error = image_terminal_stage(Err::<(Confirmed<()>, Option<u64>), _>(41u64));
    let ghost decision = stage;
    let ghost applied = valid;
    let ghost prior = replayed;
    let ghost without_write = missing;
    let ghost failure = error;
    let ghost exact = (decision matches ImageTerminalStage::Commit(write)
        ==> (staged matches Ok((Confirmed::Applied(_), Some(held))) && held == write))
        && (decision matches ImageTerminalStage::Abort(result) ==> match staged {
            Ok((status, write)) => result == Ok(status) && (!(status is Applied) || write is None),
            Err(failure) => result == Err(failure),
        });
    assert(exact && (applied matches ImageTerminalStage::Commit(17)) && (prior matches ImageTerminalStage::Abort(Ok(Confirmed::Replayed(())))) && (without_write matches ImageTerminalStage::Abort(Ok(Confirmed::Applied(())))) && (failure matches ImageTerminalStage::Abort(Err(41)))); // checks image_terminal_stage_result with image_update_client::check_image_terminal_stage in fenced_timeout::image_update::only_the_applied_terminal_write_can_commit
}

pub fn check_paused_image_source(original: PublishedBinding<'_>, stopped: PublishedBinding<'_>, anchor: u64) {
    let generation = paused_image_source(original, stopped, anchor);
    let saved = PublishedBinding { runtime: "rt", image: "old", generation: Some(7), boot: None, bound_at: "at" };
    let retained = paused_image_source(saved, saved, 9);
    let parked = paused_image_source(saved, PublishedBinding { generation: Some(9), ..saved }, 9);
    let stale = paused_image_source(saved, PublishedBinding { generation: Some(8), ..saved }, 9);
    let wrong = paused_image_source(saved, PublishedBinding { boot: Some("another-boot"), ..saved }, 9);
    let wrong_image = paused_image_source(saved, PublishedBinding { image: "new", generation: Some(9), ..saved }, 9);
    proof { reveal_strlit("old"); reveal_strlit("new"); }
    let ghost exact = generation is Some ==> generation == stopped.generation
        && original.runtime@ == stopped.runtime@ && original.image@ == stopped.image@
        && (generation == Some(anchor)
            || (stopped.generation == original.generation && stopped.bound_at@ == original.bound_at@
                && match (stopped.boot, original.boot) {
                    (None, None) => stopped.boot is None && original.boot is None,
                    (Some(a), Some(b)) => a@ == b@,
                    _ => stopped.boot is None && original.boot is None,
                }));
    assert(exact && retained == Some(7) && parked == Some(9) && stale is None && wrong is None && wrong_image is None); // checks paused_image_source_result with image_update_client::check_paused_image_source in fenced_timeout::image_update::paused_receipt_uses_the_original_or_the_confirmed_anchor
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

pub fn check_memory_image_publication(plan: &MemoryImageWrite, read: MemoryImageRead) {
    let ghost observed = read;
    let step = memory_image_publication(plan, read);
    let bind = MemoryImageWrite::Bind(8);
    let retained = MemoryImageWrite::Retain;
    let first = memory_image_publication(&bind, MemoryImageRead::Pending);
    let unchanged = memory_image_publication(&retained, MemoryImageRead::Pending);
    let validated = memory_image_publication(&bind, MemoryImageRead::Validated(true));
    let failed = memory_image_publication(&bind, MemoryImageRead::Validated(false));
    let exact = memory_image_publication(&bind, MemoryImageRead::Finished { completed: true, exact: true });
    let changed = memory_image_publication(&retained, MemoryImageRead::Finished { completed: true, exact: false });
    let incomplete = memory_image_publication(&bind, MemoryImageRead::Finished { completed: false, exact: true });
    let ghost safe = (step matches MemoryImageStep::Bind(generation) ==> *plan == MemoryImageWrite::Bind(generation)
        && observed is Pending)
        && (step is Complete ==> plan is Retain && observed is Pending
            || plan is Bind && (observed matches MemoryImageRead::Validated(valid) && valid))
        && (step is Accept ==> !(plan is Refuse) && (observed matches MemoryImageRead::Finished {
            completed, exact: same } && completed && same));
    assert(safe && (first matches MemoryImageStep::Bind(8)) && unchanged is Complete && validated is Complete && failed is Refuse && exact is Accept && changed is Refuse && incomplete is Refuse); // checks memory_image_publication_result with image_update_client::check_memory_image_publication in fenced_timeout::image_update::memory_publication_requires_the_pinned_generation
}

pub fn check_dispatch_receiver(
    expected: DispatchIdentity<'_>, observed: DispatchIdentity<'_>, original: Option<&str>, boot: &str, valid: bool,
) {
    let accepted = dispatch_receiver(expected, observed, original, boot, valid);
    let receiver = DispatchIdentity { runtime: "rt", sandbox: "sandbox", generation: 8, home: "home" };
    let repeated = dispatch_receiver(receiver, receiver, Some("11111111111111111111111111111111"),
        "11111111111111111111111111111111", true);
    let sized = dispatch_receiver(receiver, receiver, None, boot, true);
    let drift = dispatch_receiver(receiver, DispatchIdentity { generation: 9, ..receiver },
        None, "11111111111111111111111111111111", true);
    proof {
        reveal_strlit("11111111111111111111111111111111");
    }
    let ghost bytes = boot.spec_bytes();
    let ghost lower_hex = forall |i: int| 0 <= i < bytes.len()
        ==> (48 <= #[trigger] bytes[i] <= 57 || 97 <= bytes[i] <= 102);
    let ghost authorized = accepted <==> valid && expected.runtime@ == observed.runtime@
        && expected.sandbox@ == observed.sandbox@ && expected.home@ == observed.home@
        && expected.generation == observed.generation
        && !(original matches Some(previous) && previous@ == boot@)
        && bytes.len() == 32 && lower_hex;
    let ghost wrong_width = bytes.len() != 32 ==> !sized;
    assert(authorized && wrong_width && !repeated && !drift); // checks dispatch_receiver_result with image_update_client::check_dispatch_receiver in fenced_timeout::image_update::dispatch_binds_the_actual_receiver_and_fresh_boot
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

pub fn check_dispatch_replay(read: Result<bool, u64>) {
    let result = dispatch_replay(read);
    let valid = dispatch_replay(Ok::<_, u64>(true));
    let expired = dispatch_replay(Ok::<_, u64>(false));
    let failed = dispatch_replay(Err(41u64));
    let ghost exact = match read {
        Ok(live) => (result == Ok(Confirmed::Replayed(())) <==> live)
            && (result == Ok(Confirmed::Superseded) <==> !live),
        Err(error) => result == Err(error),
    };
    assert(exact && valid == Ok(Confirmed::Replayed(())) && expired == Ok(Confirmed::Superseded) && failed == Err(41)); // checks dispatch_replay_result with image_update_client::check_dispatch_replay in fenced_timeout::image_update::dispatch_replays_only_the_complete_stored_batch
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

pub fn check_image_participant_row(count: usize, maximum: usize, read: Result<u64, u64>) {
    let row = image_participant_row(count, maximum, read);
    let last = image_participant_row(255, 256, Ok::<_, u64>(17u64));
    let overflow = image_participant_row(256, 256, Ok::<_, u64>(17u64));
    let failed = image_participant_row(255, 256, Err::<u64, _>(41u64));
    let excess = image_participant_row(256, 256, Err::<u64, _>(41u64));
    assert((row is None <==> count == maximum) && (row == Some(read) <==> count != maximum) && last == Some(Ok(17)) && overflow is None && failed == Some(Err(41)) && excess is None); // checks image_participant_row_result with image_update_client::check_image_participant_row in fenced_timeout::image_update::only_idle_paused_agents_with_their_ready_worktrees_reopen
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

pub fn check_image_publication_material(current: ImagePublicationCredential, read: ImageCredentialRead) {
    let ghost observed = read;
    let step = image_publication_material(current, read);
    let credential = ImagePublicationCredential { identity_matches: true, unchanged: true, current: true, pending: false };
    let start = image_publication_material(credential, ImageCredentialRead::Pending);
    let next = image_publication_material(credential, ImageCredentialRead::Source(true));
    let checked = image_publication_material(credential, ImageCredentialRead::Connection(true));
    let stale = image_publication_material(ImagePublicationCredential { identity_matches: false, ..credential },
        ImageCredentialRead::Pending);
    let pending = image_publication_material(ImagePublicationCredential { pending: true, ..credential },
        ImageCredentialRead::Connection(true));
    let changed = image_publication_material(ImagePublicationCredential { unchanged: false, ..credential },
        ImageCredentialRead::Connection(true));
    let refused = image_publication_material(credential, ImageCredentialRead::Source(false));
    let ghost scope = !(step is Refuse) ==> current.identity_matches;
    let ghost exact = (step is CheckSource ==> observed is Pending)
        && (step is CheckConnection ==> (observed matches ImageCredentialRead::Source(verified) && verified))
        && (step is Publish ==> (observed matches ImageCredentialRead::Connection(verified) && verified)
            && current.unchanged && current.current && !current.pending);
    assert(scope && exact && start is CheckSource && next is CheckConnection && checked is Publish && pending is Refuse && stale is Refuse && changed is Refuse && refused is Refuse); // checks image_publication_material_result with image_update_client::check_image_publication_material in fenced_timeout::image_update::publication_requires_current_credential_material
}

pub fn check_image_publication_roster(count: usize, changes: usize, tombstones_match: bool) {
    let accepted = image_publication_roster(count, changes, tombstones_match);
    let empty = image_publication_roster(0, 0, true);
    let missing = image_publication_roster(2, 1, true);
    let changed = image_publication_roster(2, 2, false);
    assert((accepted <==> count == changes && tombstones_match) && empty && !missing && !changed); // checks image_publication_roster_result with image_update_client::check_image_publication_roster in fenced_timeout::image_update::reopened_conversation_requires_the_exact_child_and_receipt
}

pub fn check_image_child_write(status: AgentStatus, attached: bool, format: Option<bool>) {
    let step = image_child_write(status, attached, format);
    let missing = image_child_write(AgentStatus::Ready, false, None);
    let extra = image_child_write(AgentStatus::Paused, true, Some(true));
    let pending = image_child_write(AgentStatus::Ready, true, None);
    let carried = image_child_write(AgentStatus::Ready, true, Some(true));
    let legacy = image_child_write(AgentStatus::Paused, false, Some(false));
    let ghost exact = (step is Refuse <==> attached != (status is Ready))
        && (step is ReadFormat <==> format is None && attached == (status is Ready))
        && (step is Retained ==> (format matches Some(scoped) && scoped))
        && (step is Legacy ==> (format matches Some(scoped) && !scoped));
    assert(exact && missing is Refuse && extra is Refuse && pending is ReadFormat && carried is Retained && legacy is Legacy); // checks image_child_write_result with image_update_client::check_image_child_write in fenced_timeout::image_update::reopened_conversation_requires_the_exact_child_and_receipt
}

pub fn check_image_attachment(
    target: ImageAttachmentTarget<'_>, agent: ImageAttachmentAgent<'_>, attachment: ImageAttachmentProof<'_>,
) {
    let result = image_attachment(target, agent, attachment);
    let parent = ImageAttachmentTarget { owner: "owner", sandbox: "sandbox", operation: "op", fence: 7,
        slot: "agent", runtime: "runtime", boot: Some("boot"), generation: 9 };
    let child = ImageAttachmentAgent { kind: MajorOpKind::UpdateSandboxImage, operation: "op",
        previous: Some(6), owner: "owner", sandbox: "sandbox", status: AgentStatus::Ready,
        conversation: Some("conversation"), generation: Some(9) };
    let received = ImageAttachmentProof { slot: "agent", runtime: "runtime", boot: "boot",
        fence: 7, operation: "effect", conversation: "conversation" };
    proof { reveal_strlit("effect"); reveal_strlit(""); }
    let advanced = image_attachment(parent, child, received);
    let successor = image_attachment(parent, ImageAttachmentAgent {
        previous: Some(11), generation: Some(12), ..child }, received);
    let overflow = image_attachment(parent, ImageAttachmentAgent { previous: Some(u64::MAX), ..child }, received);
    let stale = image_attachment(parent, child, ImageAttachmentProof { fence: 6, ..received });
    let missing = image_attachment(parent, child, ImageAttachmentProof { operation: "", ..received });
    let ghost exact = result matches Some(next) ==> (agent.previous matches Some(previous)
        && previous > 0 && next > previous && next >= target.generation
        && (next == target.generation || next as int == previous as int + 1)
        && agent.generation == Some(next) && agent.kind is UpdateSandboxImage
        && agent.operation@ == target.operation@ && agent.status is Ready
        && agent.owner@ == target.owner@ && agent.sandbox@ == target.sandbox@
        && attachment.slot@ == target.slot@ && attachment.runtime@ == target.runtime@
        && (target.boot matches Some(boot) && boot@ == attachment.boot@)
        && attachment.fence == target.fence && attachment.operation@.len() > 0
        && (agent.conversation matches Some(id) && id@ == attachment.conversation@));
    assert(exact && advanced == Some(9) && successor == Some(12) && stale is None && missing is None && overflow is None); // checks image_attachment_result with image_update_client::check_image_attachment in fenced_timeout::image_update::reopened_conversation_requires_the_exact_child_and_receipt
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

pub fn check_image_marker_target(admitted: Option<&str>, stored: Option<&str>) {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        image_marker_target, ImageMarkerTarget,
    };
    let step = image_marker_target(admitted, stored);
    let ghost agreed = admitted matches Some(request) && (stored matches Some(target) && request@ == target@);
    let ghost mismatch = admitted matches Some(request) && (stored matches Some(target) && request@ != target@);
    assert((step is Matched <==> agreed) && (step is Disagrees <==> mismatch)); // checks image_marker_target_result with image_update_client::check_image_marker_target in fenced_timeout::image_update::rollback_marker_requires_the_admitted_image_and_never_moves_time_back
    assert(step is Read <==> admitted is Some && stored is None);
    assert(step is Skip <==> admitted is None);
}

pub fn check_image_marker_clock(sample: &str, stored: &str) {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_marker_clock;
    use cma_types::content_digest::order::lex_less;
    let selected = image_marker_clock(sample, stored);
    let ghost past = stored.spec_bytes();
    let ghost now = sample.spec_bytes();
    let ghost ordered = (selected == sample && lex_less(past, now))
        || (selected == stored && (past == now || lex_less(now, past)));
    assert(ordered); // checks image_marker_clock_result with image_update_client::check_image_marker_clock in fenced_timeout::image_update::rollback_marker_requires_the_admitted_image_and_never_moves_time_back
    let tie = image_marker_clock(stored, stored);
    assert(tie == stored);
}

pub fn check_image_anchor_read(leg: &Option<ImageLeg>, read: cma_operation_runner::fenced_timeout::image_update_rules::ImageAnchorRead) {
    use cma_operation_runner::fenced_timeout::image_update_rules::{image_anchor_read, ImageAnchorRead};
    let step = image_anchor_read(leg, read);
    let ghost anchor = *leg matches Some(ImageLeg::Anchor);
    let missing = image_anchor_read(&Some(ImageLeg::Anchor), ImageAnchorRead::Original(None));
    assert((step is Corrupt <==> anchor && read matches ImageAnchorRead::Original(None)) && missing is Corrupt); // checks image_anchor_read_result with image_update_client::check_image_anchor_read in fenced_timeout::image_update::anchor_read_checks_scope_then_original_generation
    assert(step is ReadTarget <==> anchor && read is Scope);
    assert(step is ReadSandbox <==> anchor && read matches ImageAnchorRead::Original(Some(_)));
    assert(step is Conflict <==> !anchor);
}

pub fn check_image_anchor_replay(stored: AnchorReservation<'_>, proposed: AnchorReservation<'_>) {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_anchor_replay;
    let same = image_anchor_replay(stored, proposed);
    let ghost identity = stored.target.operation@ == proposed.target.operation@
        && stored.target.origin == proposed.target.origin
        && stored.target.runtime@ == proposed.target.runtime@
        && stored.target.target_generation == proposed.target.target_generation
        && stored.suspended_generation == proposed.suspended_generation;
    let ghost closure = match (stored.closed_launch, proposed.closed_launch) {
        (Some(a), Some(b)) => a.operation@ == b.operation@ && a.runtime@ == b.runtime@
            && a.generation == b.generation && a.action == b.action && a.uid@ == b.uid@
            && a.version@ == b.version@,
        _ => stored.closed_launch is None && proposed.closed_launch is None,
    };
    assert(same <==> identity && closure); // checks image_anchor_replay_result with image_update_client::check_image_anchor_replay in fenced_timeout::image_update::anchor_replay_compares_finality_without_replacing_the_deadline
    let retained = image_anchor_replay(stored, AnchorReservation { deadline: 1, ..stored });
    assert(retained);
}

pub fn check_image_directories(
    acknowledged: &[cma_operation_runner::fenced_timeout::image_update_rules::ImageDirectory<'_>],
    dispatched: &[cma_operation_runner::fenced_timeout::image_update_rules::ImageDirectory<'_>],
) {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_directories_match;
    let same = image_directories_match(acknowledged, dispatched);
    let ghost exact = acknowledged.len() == dispatched.len()
        && (forall|i: int| 0 <= i < acknowledged.len() ==>
            (#[trigger] acknowledged[i]).home@ == (#[trigger] dispatched[i]).home@
            && acknowledged[i].incarnation@ == dispatched[i].incarnation@
            && acknowledged[i].path@ == dispatched[i].path@);
    assert(same <==> exact); // checks image_directories_result with image_update_client::check_image_directories in fenced_timeout::image_update::acknowledgement_matches_each_directory_in_dispatch_order
    let empty = image_directories_match(&[], &[]);
    assert(empty);
}

pub fn check_image_directory_source<P, E>(stored: Result<Option<P>, E>) {
    use cma_operation_runner::fenced_timeout::image_update_rules::{image_directory_source, ImageDirectorySource};
    let ghost input = stored;
    let step = image_directory_source(stored);
    let ghost outcome = step;
    let ghost exact = match outcome {
        Ok(ImageDirectorySource::Replay(list)) => input == Ok(Some(list)),
        Ok(ImageDirectorySource::ReadPending) => input == Ok(None),
        Err(error) => input == Err(error),
    };
    let replay = image_directory_source::<u64, u64>(Ok(Some(0)));
    let missing = image_directory_source::<u64, u64>(Ok(None));
    let malformed = image_directory_source::<u64, u64>(Err(17));
    assert(exact && (replay matches Ok(ImageDirectorySource::Replay(0))) && missing matches Ok(ImageDirectorySource::ReadPending)); // checks image_directory_source_result with image_update_client::check_image_directory_source in fenced_timeout::image_update::only_an_absent_dispatch_reads_pending_directories
    assert(malformed == Err(17));
}

pub fn check_image_required_dispatch<P>(stored: Option<(P, bool)>) {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_required_dispatch;
    let ghost observed = stored;
    let selected = image_required_dispatch(stored);
    let ghost outcome = selected;
    let ghost exact = match outcome {
        Ok(dispatch) => observed matches Some((held, valid)) && valid && held == dispatch,
        Err(_) => observed is None || (observed matches Some((_, valid)) && !valid),
    };
    let absent = image_required_dispatch::<u64>(None);
    let other = image_required_dispatch(Some((31, false)));
    assert(exact && absent is Err && other is Err); // checks image_required_dispatch_result with image_update_client::check_image_required_dispatch in fenced_timeout::image_update::terminal_replay_checks_the_exact_dispatch_and_pause_identity
}

pub fn check_image_replay_guard<P>(field: cma_operation_runner::fenced_timeout::image_update_rules::ImageReplayField<P>) {
    use cma_operation_runner::fenced_timeout::image_update_rules::{image_replay_guard, ImageReplayField, ImageReplayGuard};
    let ghost observed = field;
    let guard = image_replay_guard(field);
    let ghost outcome = guard;
    let ghost exact = match outcome {
        ImageReplayGuard::WholeValue => observed matches ImageReplayField::Value(None),
        ImageReplayGuard::IntegerAndValue => observed matches ImageReplayField::Value(Some(_)),
        ImageReplayGuard::Successor => observed matches ImageReplayField::Pause(None),
        ImageReplayGuard::ExactPause(pause) => observed matches ImageReplayField::Pause(Some(held)) && held == pause,
    };
    let successor = image_replay_guard::<u64>(ImageReplayField::Pause(None));
    let notice = image_replay_guard(ImageReplayField::Pause(Some(9u64)));
    assert(exact && successor is Successor && notice matches ImageReplayGuard::ExactPause(9)); // checks image_replay_guard_result with image_update_client::check_image_replay_guard in fenced_timeout::image_update::terminal_replay_checks_the_exact_dispatch_and_pause_identity
}

pub fn check_image_credential_ledger(
    before: cma_operation_runner::fenced_timeout::image_update_rules::ImageCredentialLedger<'_>,
    after: cma_operation_runner::fenced_timeout::image_update_rules::ImageCredentialLedger<'_>,
    identity: cma_operation_runner::fenced_timeout::image_update_rules::ImageCredentialIdentity,
) {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        image_credential_ledger, ImageCredentialIdentity, ImageCredentialLedger,
    };
    let same = image_credential_ledger(before, after, identity);
    let ghost scopes = match (before.scope, after.scope) {
        (Some(a), Some(b)) => {
            let connection = match (a.connection, b.connection) {
                (Some((name, id)), Some((other, other_id))) => name@ == other@ && id@ == other_id@,
                _ => a.connection is None && b.connection is None,
            };
            connection && a.revision == b.revision && a.authorized_by@ == b.authorized_by@
                && a.authorized_at@ == b.authorized_at@ && a.floor == b.floor
                && cma_sandbox_domain::runtime_binding::exact_runtime_binding_fields(a.runtime)
                    == cma_sandbox_domain::runtime_binding::exact_runtime_binding_fields(b.runtime)
                && a.services.len() == b.services.len()
                && (forall|j: int| 0 <= j < a.services.len() ==>
                    (#[trigger] a.services[j])@ == (#[trigger] b.services[j])@)
                && a.runtime_services.len() == b.runtime_services.len()
                && (forall|j: int| 0 <= j < a.runtime_services.len() ==>
                    (#[trigger] a.runtime_services[j])@ == (#[trigger] b.runtime_services[j])@)
        }
        _ => before.scope is None && after.scope is None,
    };
    let ghost grants = before.grants.len() == after.grants.len()
        && (forall|i: int| 0 <= i < before.grants.len() ==> {
            let a = #[trigger] before.grants[i];
            let b = #[trigger] after.grants[i];
            a.authorized_by@ == b.authorized_by@ && a.authorized_at@ == b.authorized_at@
                && a.floor == b.floor && a.services.len() == b.services.len()
                && (forall|j: int| 0 <= j < a.services.len() ==>
                    (#[trigger] a.services[j])@ == (#[trigger] b.services[j])@)
        });
    let ghost exact = identity.source && identity.current && identity.pending && scopes && grants
        && before.key_generation == after.key_generation
        && before.delivered == after.delivered && before.sign_in == after.sign_in
        && before.reaches.len() == after.reaches.len()
        && (forall|i: int| 0 <= i < before.reaches.len() ==>
            (#[trigger] before.reaches[i])@ == (#[trigger] after.reaches[i])@)
        && before.revoke_debt.len() == after.revoke_debt.len()
        && (forall|i: int| 0 <= i < before.revoke_debt.len() ==>
            (#[trigger] before.revoke_debt[i]).0@ == (#[trigger] after.revoke_debt[i]).0@
            && before.revoke_debt[i].1@ == after.revoke_debt[i].1@);
    let initial = ImageCredentialLedger {
        reaches: &[], grants: &[], scope: None, key_generation: 7, delivered: true,
        revoke_debt: &[], sign_in: 1,
    };
    let matched = ImageCredentialIdentity { source: true, current: true, pending: true };
    let unchanged = image_credential_ledger(initial, initial, matched);
    let changed = image_credential_ledger(initial, ImageCredentialLedger { sign_in: 2, ..initial }, matched);
    assert((same <==> exact) && unchanged && !changed); // checks image_credential_ledger_result with image_update_client::check_image_credential_ledger in fenced_timeout::image_update::publication_preserves_every_credential_coordinate
    let wrong = image_credential_ledger(initial, initial, ImageCredentialIdentity { current: false, ..matched });
    assert(!wrong);
}

pub fn check_image_dispatch_match(
    stored: cma_operation_runner::fenced_timeout::image_update_rules::ImageDispatch<'_>,
    used: Option<cma_operation_runner::fenced_timeout::image_update_rules::ImageDispatch<'_>>,
    directories_match: bool,
) {
    use cma_operation_runner::fenced_timeout::image_update_rules::{image_dispatch_match, ImageDispatch};
    let same = image_dispatch_match(stored, used, directories_match);
    let ghost exact = used is Some
        && stored.runtime@ == used->Some_0.runtime@
        && stored.sandbox@ == used->Some_0.sandbox@
        && stored.generation == used->Some_0.generation
        && stored.home@ == used->Some_0.home@
        && stored.boot@ == used->Some_0.boot@
        && stored.digest@ == used->Some_0.digest@
        && directories_match;
    let batch = ImageDispatch {
        runtime: "runtime",
        sandbox: "sandbox",
        generation: 4,
        home: "home",
        boot: "boot",
        digest: "digest",
    };
    let shifted = ImageDispatch {
        runtime: "runtime",
        sandbox: "sandbox",
        generation: 9,
        home: "home",
        boot: "boot",
        digest: "digest",
    };
    let matched = image_dispatch_match(batch, Some(batch), true);
    let absent = image_dispatch_match(batch, None, true);
    let directories = image_dispatch_match(batch, Some(batch), false);
    let generation = image_dispatch_match(batch, Some(shifted), true);
    assert((same <==> exact) && matched && !absent && !directories && !generation); // checks image_dispatch_match_result with image_update_client::check_image_dispatch_match in fenced_timeout::image_update::dispatch_receipt_matches_every_coordinate_and_directory
}

pub fn check_image_replay_leg() {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_replay_leg;
    let rollback = image_replay_leg(true);
    let forward = image_replay_leg(false);
    assert(rollback.phase@ == "fencing_rollback"@ && rollback.dispatch@ == "op_image_update_anchor_dispatch"@ && forward.phase@ == "executing"@ && forward.dispatch@ == "op_image_update_target_dispatch"@); // checks image_replay_leg_result with image_update_client::check_image_replay_leg in fenced_timeout::image_update::replay_keeps_the_exact_leg_and_proof
}

pub fn check_image_replay_proof() {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_replay_proof;
    let absent = image_replay_proof::<u64>(None);
    let held = image_replay_proof(Some((11u64, true)));
    let wrong = image_replay_proof(Some((11u64, false)));
    assert(absent == Ok(None) && held == Ok(Some(11u64)) && wrong is Err); // checks image_replay_proof_result with image_update_client::check_image_replay_proof in fenced_timeout::image_update::replay_keeps_the_exact_leg_and_proof
}

fn parent_equal(left: &u8, right: &u8) -> (same: bool)
    ensures same == (*left == *right),
{
    *left == *right
}

fn parent_blocked(left: &u8, right: &u8) -> (same: bool)
    requires false,
    ensures same == (*left == *right),
{
    *left == *right
}

pub fn check_image_memory_parent() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        image_memory_parent, image_memory_parent_one_answer,
    };
    let expected = 7u8;
    let proposed = 7u8;
    let other = 8u8;
    proof {
        assert(parent_equal.ensures((&expected, &proposed), true));
        assert(parent_equal.ensures((&expected, &other), false));
        assert(image_memory_parent_one_answer(true, &expected, &proposed, parent_equal));
        assert(image_memory_parent_one_answer(true, &expected, &other, parent_equal));
        assert(image_memory_parent_one_answer(false, &expected, &proposed, parent_blocked));
    }
    let accepted = image_memory_parent(true, &expected, &proposed, parent_equal);
    let mismatch = image_memory_parent(true, &expected, &other, parent_equal);
    let skipped = image_memory_parent(false, &expected, &proposed, parent_blocked);
    assert(accepted && !mismatch && !skipped); // checks image_memory_parent_result with image_update_client::check_image_memory_parent in fenced_timeout::image_update::memory_publication_compares_the_complete_parent_only_after_completion
}

pub fn check_image_failure_origin(origin: cma_operation_runner::fenced_timeout::image_update_rules::ImageFailureOrigin) {
    use cma_operation_runner::fenced_timeout::image_update_rules::{image_failure_origin, ImageFailureOrigin};
    let failure = image_failure_origin(origin);
    let ghost exact = (failure is StaleFence <==> origin is AdapterStaleFence)
        && (failure is Conflict <==> origin is StoreConflict)
        && (failure is NotFound <==> origin is StoreNotFound)
        && (failure is Unavailable <==> (origin is AdapterUnavailable || origin is StoreUnavailable));
    let stale = image_failure_origin(ImageFailureOrigin::AdapterStaleFence);
    let target_exit = image_failure_origin(ImageFailureOrigin::AdapterRuntimeTargetStartupExited);
    let corrupt = image_failure_origin(ImageFailureOrigin::StoreCorrupt);
    assert(exact && stale is StaleFence && target_exit is Refused && corrupt is Refused); // checks image_failure_origin_result with image_update_client::check_image_failure_origin in fenced_timeout::image_update::adapter_and_store_failures_preserve_the_original_worker_disposition
}

/// The same inputs have one answer.
proof fn image_memory_parent_has_one_answer<'a, T, F: FnOnce(&'a T, &'a T) -> bool>(
    completed: bool, expected: &'a T, proposed: &'a T, equal: F, one: bool, other: bool,
)
    requires
        cma_operation_runner::fenced_timeout::image_update_rules::image_memory_parent_one_answer(completed, expected, proposed, equal),
        cma_operation_runner::fenced_timeout::image_update_rules::image_memory_parent_result(completed, expected, proposed, equal, one),
        cma_operation_runner::fenced_timeout::image_update_rules::image_memory_parent_result(completed, expected, proposed, equal, other),
    ensures
        one == other,
{
}

pub fn check_image_immutable_target(parts: Option<(&[u8], bool)>) {
    use cma_operation_runner::fenced_timeout::image_update_rules::{image_immutable_target, image_name_byte};
    let valid = image_immutable_target(parts);
    let ghost exact = parts matches Some((name, digest)) && digest && 0 < name.len() <= 2_048
        && (forall|i: int| 0 <= i < name.len() ==> {
            let byte = #[trigger] name@[i];
            (48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122)
                || (i > 0 && i + 1 < name.len()
                    && (byte == 45 || byte == 46 || byte == 47 || byte == 58 || byte == 95)
                    && !(byte == 47 && name@[i-1] == 47))
        });
    proof {
        if let Some((name, _)) = parts {
            if valid {
                assert forall|i: int| 0 <= i < name.len() implies {
                    let byte = #[trigger] name@[i];
                    (48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122)
                        || (i > 0 && i + 1 < name.len()
                            && (byte == 45 || byte == 46 || byte == 47 || byte == 58 || byte == 95)
                            && !(byte == 47 && name@[i-1] == 47))
                } by {
                    assert(image_name_byte(name@, i));
                };
            }
            if exact {
                assert forall|i: int| 0 <= i < name.len() implies #[trigger] image_name_byte(name@, i) by {
                    let byte = name@[i];
                    assert((48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122)
                        || (i > 0 && i + 1 < name.len()
                            && (byte == 45 || byte == 46 || byte == 47 || byte == 58 || byte == 95)
                            && !(byte == 47 && name@[i-1] == 47)));
                };
            }
        }
    }
    assert(valid <==> exact);
    let absent = image_immutable_target(None);
    let blank: &[u8] = &[];
    let one: &[u8] = &[65u8];
    proof {
        assert(blank@.len() == 0);
        assert(one@.len() == 1 && one@[0] == 65);
        assert forall|i: int| 0 <= i < one.len() implies #[trigger] image_name_byte(one@, i) by {
            assert(i == 0);
        };
    }
    let empty = image_immutable_target(Some((blank, true)));
    let good = image_immutable_target(Some((one, true)));
    let wrong = image_immutable_target(Some((one, false)));
    assert(!absent);
    assert(!empty);
    assert(!wrong);
    assert(good); // checks image_immutable_target_result with image_update_client::check_image_immutable_target in fenced_timeout::image_update::immutable_target_rejects_malformed_names_and_bad_digests
}

pub fn check_image_recovery_guard(qualified: bool, sandbox: &str, fence: u64) {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_recovery_guard;
    let result = image_recovery_guard(qualified, sandbox, fence);
    let ghost exact = match result {
        Some(write) => qualified && write.sandbox@ == sandbox@ && write.fence == fence
            && write.phase is Executing && write.status@ == "rotating"@
            && write.comparison@ == "$lt"@ && write.clock@ == "$$NOW"@
            && write.deadline@ == "$op_lease.deadline_at_ms"@,
        None => !qualified,
    };
    let absent = image_recovery_guard(false, "other", 7);
    let bound = image_recovery_guard(true, "sandbox", 8);
    assert(exact && absent is None && bound is Some && bound->Some_0.comparison@ == "$lt"@); // checks image_recovery_guard_result with image_update_client::check_image_recovery_guard in fenced_timeout::image_update::quiescence_write_requires_the_current_fence_and_strict_server_clock
}

pub fn check_image_terminal_failure<F>(existing: Option<F>, cause: RollbackCause) {
    use cma_operation_runner::fenced_timeout::image_update_rules::{image_terminal_failure, ImageTerminalFailure};
    let ghost held = existing;
    let result = image_terminal_failure(existing, cause);
    let ghost outcome = result;
    let ghost exact = match outcome {
        ImageTerminalFailure::Retain(saved) => held == Some(saved),
        ImageTerminalFailure::Record(reason) => held is None && reason == cause,
    };
    let preserved = image_terminal_failure(Some(9u64), RollbackCause::Deadline);
    let fresh = image_terminal_failure::<u64>(None, RollbackCause::EffectRefused);
    assert(exact && (preserved matches ImageTerminalFailure::Retain(9)) && fresh matches ImageTerminalFailure::Record(RollbackCause::EffectRefused)); // checks image_terminal_failure_result with image_update_client::check_image_terminal_failure in fenced_timeout::image_update::terminal_failure_preserves_the_first_cause
}

pub fn check_image_recorded_rollback<E>(field: Result<&str, E>) {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_recorded_rollback;
    let ghost observed = field;
    let saved = image_recorded_rollback(field);
    let ghost exact = match saved {
        Some(image) => observed matches Ok(rollback) && image@ == rollback@,
        None => observed is Err,
    };
    let missing = image_recorded_rollback::<u64>(Err(1));
    let empty = image_recorded_rollback::<u64>(Ok(""));
    assert(exact && missing is None && empty is Some); // checks image_recorded_rollback_result with image_update_client::check_image_recorded_rollback in fenced_timeout::image_update::recorded_rollback_requires_an_actual_string_field
}

pub fn check_image_park_failure(
    target: Option<&str>, current: Option<&cma_sandbox_domain::lease::ActiveOpLease>,
    expected: &cma_sandbox_domain::lease::ActiveOpLease, recorded: bool, time_valid: bool,
) {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_park_failure;
    use cma_sandbox_domain::lease::lease_facts;
    let allowed = image_park_failure(target, current, expected, recorded, time_valid);
    let ghost exact = target is Some && (current matches Some(held) && lease_facts(held) == lease_facts(expected))
        && !(lease_facts(expected).7 is FencingRollback && recorded) && time_valid;
    let absent = image_park_failure(None, Some(expected), expected, false, true);
    let invalid = image_park_failure(Some("image"), Some(expected), expected, false, false);
    assert((allowed <==> exact) && !absent && !invalid); // checks image_park_failure_result with image_update_client::check_image_park_failure in fenced_timeout::image_update::parked_failure_needs_the_same_raw_lease_and_valid_time
}

pub fn check_image_home_claim(expected: bool, authority: bool, pool: bool, matched: Option<bool>) {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_home_claim;
    let accepted = image_home_claim(expected, authority, pool, matched);
    let ghost exact = (!expected && !authority && !pool)
        || (expected && authority && (matched matches Some(same) && same));
    let local = image_home_claim(false, false, false, None);
    let missing = image_home_claim(true, true, true, None);
    let detached = image_home_claim(true, true, false, Some(true));
    assert((accepted <==> exact) && local && !missing && detached); // checks image_home_claim_result with image_update_client::check_image_home_claim in fenced_timeout::image_update::receiver_home_requires_the_original_claim_or_an_unclaimed_local_volume
}

pub fn check_image_home_identity<H, E>(read: Result<H, E>) {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_home_identity;
    let ghost observed = read;
    let home = image_home_identity(read);
    let ghost outcome = home;
    let ghost exact = match outcome {
        Some(identity) => observed == Ok(identity),
        None => observed is Err,
    };
    let failed = image_home_identity::<u64, u64>(Err(1));
    let read = image_home_identity::<u64, u64>(Ok(7));
    assert(exact && failed is None && read == Some(7)); // checks image_home_identity_result with image_update_client::check_image_home_identity in fenced_timeout::image_update::receiver_home_identity_preserves_only_the_successful_observation
}

pub fn check_image_provider_generation(observed: Option<u64>, reserved: Option<u64>, source: u64) {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_provider_generation;
    let generation = image_provider_generation(observed, reserved, source);
    let ghost exact = match (observed, reserved) {
        (Some(actual), _) => generation == actual,
        (None, Some(held)) => generation == held,
        (None, None) => generation == source,
    };
    let overlap = image_provider_generation(Some(3), Some(2), 1);
    let fallback = image_provider_generation(None, Some(2), 1);
    assert(exact && overlap == 3 && fallback == 2); // checks image_provider_generation_result with image_update_client::check_image_provider_generation in fenced_timeout::image_update::recovery_uses_observed_then_reserved_then_source_generation
}

pub fn check_image_recovery_floor(
    generation: u64,
    source: u64,
    high_water: u64,
    quiesced: bool,
    boot: bool,
    absent: bool,
    conversations: usize,
) {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_recovery_floor;
    let allowed = image_recovery_floor(generation, source, high_water, quiesced, boot, absent, conversations);
    let ghost exact = !boot && absent && conversations == 0 && source < generation
        && generation <= high_water && (quiesced || generation == high_water);
    let before = image_recovery_floor(2, 1, 3, false, false, true, 0);
    let after = image_recovery_floor(2, 1, 3, true, false, true, 0);
    assert((allowed <==> exact) && !before && after); // checks image_recovery_floor_result with image_update_client::check_image_recovery_floor in fenced_timeout::image_update::recovery_floor_advances_only_after_quiescence
}

pub fn check_image_recovery_predecessor(
    reserved: Option<&str>,
    predecessor: Option<&cma_sandbox_domain::lease::ActiveOpLease>,
    operation: Option<&cma_sandbox_domain::lease::ActiveOpLease>,
) {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_recovery_predecessor;
    let allowed = image_recovery_predecessor(reserved, predecessor, operation);
    let ghost exact = (reserved is None && predecessor is None)
        || (reserved matches Some(id) && predecessor matches Some(old) && operation matches Some(current)
            && cma_sandbox_domain::lease::lease_facts(current).1 is UpdateSandboxImage
            && cma_sandbox_domain::lease::lease_facts(old).1 is ReviveSandbox
            && cma_sandbox_domain::lease::lease_facts(old).7 is Executing
            && cma_sandbox_domain::lease::lease_facts(old).0 == id@
            && cma_sandbox_domain::lease::lease_facts(old).0 != cma_sandbox_domain::lease::lease_facts(current).0
            && !cma_sandbox_domain::lease::lease_origin_rule(old, 0)
            && cma_sandbox_domain::lease::lease_facts(old).2 < u64::MAX
            && cma_sandbox_domain::lease::lease_origin_rule(current,
                (cma_sandbox_domain::lease::lease_facts(old).2 + 1) as u64));
    let local = image_recovery_predecessor(None, None, None);
    let missing = image_recovery_predecessor(Some("old"), None, operation);
    assert((allowed <==> exact) && local && !missing); // checks image_recovery_predecessor_result with image_update_client::check_image_recovery_predecessor in fenced_timeout::image_update::recovery_reservation_requires_the_exact_previous_revive
}

pub fn check_image_plan_size(fields: Option<usize>, encoded: Option<usize>) {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_plan_size;
    let allowed = image_plan_size(fields, encoded);
    let ghost exact = (fields matches Some(count) && count > 0)
        && (encoded is None || (encoded matches Some(bytes) && bytes <= 65_536));
    let empty = image_plan_size(Some(0), None);
    let limit = image_plan_size(Some(1), Some(65_536));
    let excess = image_plan_size(Some(1), Some(65_537));
    assert((allowed <==> exact) && !empty && limit && !excess); // checks image_plan_size_result with image_update_client::check_image_plan_size in fenced_timeout::image_update::provider_plan_requires_an_object_and_checks_the_serialized_size
}

pub fn check_image_plan_digest(required: bool, expected: &str, digest: Option<&str>) {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_plan_digest;
    let allowed = image_plan_digest(required, expected, digest);
    let ghost exact = required && (digest matches Some(observed) && observed@ == expected@);
    let missing = image_plan_digest(true, "plan", None);
    let optional = image_plan_digest(false, "plan", Some("plan"));
    let same = image_plan_digest(true, "plan", Some("plan"));
    assert((allowed <==> exact) && !missing && !optional && same); // checks image_plan_digest_result with image_update_client::check_image_plan_digest in fenced_timeout::image_update::provider_plan_must_be_required_and_keep_its_exact_digest
}

pub fn check_image_recovery_identity(
    recorded: cma_operation_runner::fenced_timeout::image_update_rules::ImageRecoveryIdentity<'_>,
    current: cma_operation_runner::fenced_timeout::image_update_rules::ImageRecoveryIdentity<'_>,
) {
    use cma_operation_runner::fenced_timeout::image_update_rules::{image_recovery_identity, ImageRecoveryIdentity};
    let same = image_recovery_identity(recorded, current);
    let ghost exact = recorded.sandbox@ == current.sandbox@ && recorded.owner@ == current.owner@
        && recorded.profile@ == current.profile@ && recorded.revision == current.revision
        && recorded.digest@ == current.digest@;
    let pinned = ImageRecoveryIdentity { sandbox: "sandbox", owner: "owner", profile: "profile", revision: 2, digest: "digest" };
    let retained = image_recovery_identity(pinned, pinned);
    let changed = image_recovery_identity(pinned, ImageRecoveryIdentity { revision: 3, ..pinned });
    assert((same <==> exact) && retained && !changed); // checks image_recovery_identity_result with image_update_client::check_image_recovery_identity in fenced_timeout::image_update::recovery_requires_every_parent_and_profile_coordinate
}

pub fn check_image_history_set(expected: &[(&str, &str)], observed: &[(&str, &str)], submitted: usize) {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_history_set;
    let allowed = image_history_set(expected, observed, submitted);
    let ghost exact = observed.len() == submitted && expected.len() == observed.len()
        && (forall |i: int| 0 <= i < observed.len() ==>
            (#[trigger] observed[i]).0@ == (#[trigger] expected[i]).0@
            && observed[i].1@ == expected[i].1@);
    let empty = image_history_set(&[], &[], 0);
    let duplicate = image_history_set(&[], &[], 1);
    assert((allowed <==> exact) && empty && !duplicate); // checks image_history_set_result with image_update_client::check_image_history_set in fenced_timeout::image_update::recovery_history_keeps_all_agent_conversation_pairs_without_duplicates
}

pub fn check_image_recovery_receipt(
    admitted: cma_operation_runner::fenced_timeout::image_update_rules::ImageRecoveryPin<'_>,
    receipt: cma_operation_runner::fenced_timeout::image_update_rules::ImageRecoveryPin<'_>,
    absent: bool, completed: Option<u64>,
) {
    use cma_operation_runner::fenced_timeout::image_update_rules::{image_recovery_receipt, ImageRecoveryPin};
    let valid = image_recovery_receipt(admitted, receipt, absent, completed);
    let ghost exact = admitted.operation@ == receipt.operation@ && admitted.runtime@ == receipt.runtime@
        && admitted.generation == receipt.generation && admitted.home@ == receipt.home@
        && match (admitted.boot, receipt.boot) {
            (Some(a), Some(b)) => a@ == b@,
            _ => admitted.boot is None && receipt.boot is None,
        }
        && admitted.digest@ == receipt.digest@ && absent && completed is Some;
    let pinned = ImageRecoveryPin { operation: "op", runtime: "worker", generation: 1, home: "home", boot: None, digest: "sha" };
    let stopped = image_recovery_receipt(pinned, pinned, true, Some(1));
    let changed = image_recovery_receipt(pinned, ImageRecoveryPin { boot: Some("boot"), ..pinned }, true, Some(1));
    assert((valid <==> exact) && stopped && !changed); // checks image_recovery_receipt_result with image_update_client::check_image_recovery_receipt in fenced_timeout::image_update::quiescence_receipt_keeps_the_complete_admitted_source
}

pub fn check_image_unpublished_binding(
    pin: cma_operation_runner::fenced_timeout::image_update_rules::ImageRecoveryPin<'_>,
    operation: &str, source_generation: u64, home: &str, absent: bool, count: usize,
    suspended: Option<cma_operation_runner::fenced_timeout::image_update_rules::PublishedBinding<'_>>,
) {
    use cma_operation_runner::fenced_timeout::image_update_rules::{image_unpublished_binding, ImageRecoveryPin};
    let valid = image_unpublished_binding(pin, operation, source_generation, home, absent, count, suspended);
    let ghost exact = pin.operation@ == operation@ && pin.generation == source_generation
        && pin.home@ == home@ && (pin.boot is Some || (absent && count == 0))
        && match suspended {
            Some(binding) => binding.runtime@ == pin.runtime@ && binding.generation == Some(pin.generation)
                && !(pin.boot matches Some(boot) && binding.boot matches Some(held) && boot@ != held@),
            None => suspended is None,
        };
    let source = ImageRecoveryPin { operation: "op", runtime: "runtime", generation: 1, home: "home", boot: None, digest: "sha" };
    let empty = image_unpublished_binding(source, "op", 1, "home", true, 0, None);
    let running = image_unpublished_binding(source, "op", 1, "home", false, 0, None);
    assert((valid <==> exact) && empty && !running); // checks image_unpublished_binding_result with image_update_client::check_image_unpublished_binding in fenced_timeout::image_update::unpublished_binding_preserves_the_original_boot_and_empty_source_exception
}

pub fn check_image_recovery_progress(
    admitted: u64,
    receipt: Option<Option<u64>>,
    current: bool,
    suspended: bool,
    provision: bool,
    floor: u64,
    generation: u64,
    booted: bool,
) {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_recovery_progress;
    let allowed = image_recovery_progress(admitted, receipt, current, suspended, provision, floor, generation, booted);
    let ghost exact = match receipt {
        Some(completed) => completed matches Some(at) && at >= admitted,
        None => !current && suspended && !provision && floor >= generation
            && (floor == generation || !booted),
    };
    let unbooted = image_recovery_progress(1, None, false, true, false, 2, 1, false);
    let booted = image_recovery_progress(1, None, false, true, false, 2, 1, true);
    assert((allowed <==> exact) && unbooted && !booted); // checks image_recovery_progress_result with image_update_client::check_image_recovery_progress in fenced_timeout::image_update::recovery_progress_requires_the_suspended_source_until_a_valid_receipt
}

pub fn check_image_request_settled(
    status: SandboxStatus,
    active: bool,
    legacy: bool,
    request: Option<(bool, bool, bool, bool)>,
) {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_request_settled;
    let settled = image_request_settled(status, active, legacy, request);
    let ghost exact = request is None || (request matches Some((terminal, started, failure, transition))
        && (terminal || (legacy && (status is Active || status is Paused)
            && !active && started && failure && !transition)));
    let parked = image_request_settled(SandboxStatus::Rotating, true, true, Some((false, true, true, false)));
    let restored = image_request_settled(SandboxStatus::Active, false, true, Some((false, true, true, false)));
    assert((settled <==> exact) && !parked && restored); // checks image_request_settled_result with image_update_client::check_image_request_settled in fenced_timeout::image_update::legacy_rollback_is_settled_only_after_the_original_operation_has_ended
}

pub fn check_image_admitted_target(status: SandboxStatus, active: bool, request: Option<(&str, bool)>) {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_admitted_target;
    let target = image_admitted_target(status, active, request);
    let ghost exact = match target {
        Some(result) => active && status is Rotating
            && (request matches Some((image, started)) && started && image@ == result@),
        None => !active || !(status is Rotating) || request is None
            || (request matches Some((_, started)) && !started),
    };
    let held = image_admitted_target(SandboxStatus::Rotating, true, Some(("image", true)));
    let absent = image_admitted_target(SandboxStatus::Rotating, false, Some(("image", true)));
    assert(exact && held is Some && absent is None); // checks image_admitted_target_result with image_update_client::check_image_admitted_target in fenced_timeout::image_update::admitted_image_is_the_started_open_request_on_a_rotating_parent
}

pub fn check_image_resumed_binding(
    previous: Option<cma_operation_runner::fenced_timeout::image_update_rules::PublishedBinding<'_>>,
    target: Option<&str>,
    next: cma_operation_runner::fenced_timeout::image_update_rules::PublishedBinding<'_>,
) {
    use cma_operation_runner::fenced_timeout::image_update_rules::{image_resumed_binding, PublishedBinding};
    let valid = image_resumed_binding(previous, target, next);
    let ghost exact = previous is None || (previous matches Some(old)
        && old.runtime@ == next.runtime@
        && (match target { Some(image) => next.image@ == image@, None => next.image@ == old.image@ })
        && (next.generation matches Some(new) && (old.generation is None
            || (old.generation matches Some(prior) && prior < new)))
        && (next.boot matches Some(boot) && !(old.boot matches Some(prior) && prior@ == boot@)));
    let source = PublishedBinding { runtime: "same", image: "old", generation: Some(1), boot: None, bound_at: "at" };
    let replacement = PublishedBinding { image: "new", generation: Some(2), boot: Some("fresh"), ..source };
    let resumed = image_resumed_binding(Some(source), Some("new"), replacement);
    let stale = image_resumed_binding(Some(source), Some("new"), source);
    assert((valid <==> exact) && resumed && !stale); // checks image_resumed_binding_result with image_update_client::check_image_resumed_binding in fenced_timeout::image_update::replacement_binding_keeps_the_handle_and_changes_generation_and_boot
}

pub fn check_image_publication_target<P>(request: Option<(&str, P)>, installed: Option<&str>) {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_publication_target;
    let ghost original = request;
    let step = image_publication_target(request, installed);
    let ghost outcome = step;
    let ghost exact = match outcome {
        Ok(None) => original is None,
        Ok(Some(pending)) => original matches Some((target, held)) && pending == held
            && (installed matches Some(binding) && target@ == binding@),
        Err(_) => original matches Some((target, _))
            && !(installed matches Some(binding) && target@ == binding@),
    };
    let absent = image_publication_target::<u64>(None, None);
    let found = image_publication_target(Some(("image", 4u64)), Some("image"));
    let missing = image_publication_target(Some(("image", 4u64)), None);
    assert(exact && absent == Ok(None) && found == Ok(Some(4u64)) && missing is Err); // checks image_publication_target_result with image_update_client::check_image_publication_target in fenced_timeout::image_update::publication_only_completes_the_request_for_the_installed_image
}

pub fn check_image_publication_policy(
    transition: Option<(bool, u64)>,
    observed: Option<(bool, u64, &str)>,
    boot: Option<&str>,
) {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_publication_policy;
    let valid = image_publication_policy(transition, observed, boot);
    let ghost exact = transition is None || (transition matches Some((journal, generation))
        && observed matches Some((actual, successor, expected)) && boot matches Some(bound)
        && journal == actual && generation == successor && bound@ == expected@);
    let ordinary = image_publication_policy(None, None, None);
    let mismatch = image_publication_policy(Some((true, 2)), Some((false, 2, "b")), Some("b"));
    assert((valid <==> exact) && ordinary && !mismatch); // checks image_publication_policy_result with image_update_client::check_image_publication_policy in fenced_timeout::image_update::publication_requires_the_approved_journal_generation_and_boot
}

pub fn check_image_memory_source<T, H, B>(target: Option<T>, home: Option<H>, binding: Option<B>) {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_memory_source;
    let ghost before = (target, home, binding);
    let selected = image_memory_source(target, home, binding);
    let ghost outcome = selected;
    let ghost exact = match outcome {
        Some((image, original, next)) => before == (Some(image), Some(original), Some(next)),
        None => before.0 is None || before.1 is None || before.2 is None,
    };
    let complete = image_memory_source(Some(1u64), Some(2u64), Some(3u64));
    let missing = image_memory_source(Some(1u64), None::<u64>, Some(3u64));
    assert(exact && complete == Some((1, 2, 3)) && missing is None); // checks image_memory_source_result with image_update_client::check_image_memory_source in fenced_timeout::image_update::memory_publication_needs_all_three_original_inputs
}

pub fn check_image_quiescence_write(
    lease: &cma_sandbox_domain::lease::ActiveOpLease, holder: &str, fence: u64, operation: &str,
    now: u64, updated: Option<u64>, completed: Option<u64>, running: bool, suspended: bool,
    provisioning: bool,
) {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_quiescence_write;
    let valid = image_quiescence_write(lease, holder, fence, operation, now, updated, completed,
        running, suspended, provisioning);
    let ghost held = cma_sandbox_domain::lease::lease_facts(lease);
    let ghost exact = held.1 is UpdateSandboxImage && held.7 is Executing
        && held.4 == holder@ && held.2 == fence && held.0 == operation@
        && (now as int) * 1000 < held.5 && (now as int) * 1000 < held.6
        && !running && suspended && !provisioning
        && (updated matches Some(at) && at <= now)
        && (completed matches Some(at) && at <= now);
    let too_late = image_quiescence_write(lease, holder, fence, operation, u64::MAX, Some(0),
        Some(0), false, true, false);
    assert((valid <==> exact) && !too_late); // checks image_quiescence_write_result with image_update_client::check_image_quiescence_write in fenced_timeout::image_update::recovery_quiescence_requires_both_live_clocks_and_the_exact_worker
}

pub fn check_image_quiescence_replay(exact: Option<bool>) {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_quiescence_replay;
    let valid = image_quiescence_replay(exact);
    let fresh = image_quiescence_replay(None);
    let replay = image_quiescence_replay(Some(true));
    let changed = image_quiescence_replay(Some(false));
    assert((valid <==> (exact is None || (exact matches Some(same) && same))) && fresh && replay && !changed); // checks image_quiescence_replay_result with image_update_client::check_image_quiescence_replay in fenced_timeout::image_update::known_quiescence_accepts_only_the_original_complete_receipt
}

pub fn check_image_recovery_retryable(origin: cma_operation_runner::fenced_timeout::image_update_rules::ImageFailureOrigin) {
    use cma_operation_runner::fenced_timeout::image_update_rules::{image_recovery_retryable, ImageFailureOrigin};
    let transient = image_recovery_retryable(origin);
    let ghost exact = origin is AdapterNativeClaimNotReady || origin is AdapterRuntimeStartupHold
        || origin is AdapterUnavailable || origin is AdapterRuntimeCapacity
        || origin is AdapterTransactionCleanupCapacityExhausted || origin is AdapterAtCapacity
        || origin is AdapterInputAuthorityUnavailable || origin is AdapterPromptNotWritten
        || origin is AdapterRuntimeLedgerHold;
    let unavailable = image_recovery_retryable(ImageFailureOrigin::AdapterUnavailable);
    let rejected = image_recovery_retryable(ImageFailureOrigin::AdapterRejected);
    assert((transient <==> exact) && unavailable && !rejected); // checks image_recovery_retryable_result with image_update_client::check_image_recovery_retryable in fenced_timeout::image_update::only_nine_provider_observations_are_transient_during_original_recovery
}

pub fn check_image_recovery_schedule(
    origin: cma_operation_runner::fenced_timeout::image_update_rules::ImageFailureOrigin,
    attempts: u32, base: u128,
) {
    use cma_operation_runner::fenced_timeout::image_update_rules::{image_recovery_schedule, ImageFailureOrigin, ImageRecoverySchedule};
    let schedule = image_recovery_schedule(origin, attempts, base);
    let ghost exceeded = (origin is StoreCorrupt && attempts >= 3) || attempts >= 12;
    let ghost factor = match attempts { 0 => 1int, 1 => 2int, 2 => 4int, 3 => 8int, _ => 16int };
    let ghost scaled = (base as int) * factor;
    let ghost exact = match schedule {
        ImageRecoverySchedule::CustodyLost => origin is StoreConflict,
        ImageRecoverySchedule::Hold => !(origin is StoreConflict) && exceeded,
        ImageRecoverySchedule::Retry(delay) => !(origin is StoreConflict) && !exceeded
            && (delay as int) == if base >= 300_000_000_000 { base as int }
                else if scaled > 300_000_000_000 { 300_000_000_000int } else { scaled },
    };
    let boundary = image_recovery_schedule(ImageFailureOrigin::StoreCorrupt, 3, 1);
    let live = image_recovery_schedule(ImageFailureOrigin::StoreUnavailable, 11, 1);
    let lost = image_recovery_schedule(ImageFailureOrigin::StoreConflict, 12, 1);
    assert(exact && boundary is Hold && (live matches ImageRecoverySchedule::Retry(16)) && lost is CustodyLost); // checks image_recovery_schedule_result with image_update_client::check_image_recovery_schedule in fenced_timeout::image_update::recovery_retry_respects_the_original_budgets_and_nanosecond_cap
}

pub fn check_image_quiescence_claim(
    resource: bool, parent: &str, sandbox: &str,
    expected: &cma_sandbox_domain::lease::ActiveOpLease,
    current: Option<&cma_sandbox_domain::lease::ActiveOpLease>,
) {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_quiescence_claim;
    use cma_sandbox_domain::lease::lease_facts;
    let valid = image_quiescence_claim(resource, parent, sandbox, expected, current);
    let ghost exact = resource && parent@ == sandbox@ && lease_facts(expected).1 is UpdateSandboxImage
        && lease_facts(expected).7 is Executing && (current matches Some(held)
            && lease_facts(held) == lease_facts(expected));
    let missing = image_quiescence_claim(true, sandbox, sandbox, expected, None);
    let foreign = image_quiescence_claim(false, sandbox, sandbox, expected, Some(expected));
    assert((valid <==> exact) && !missing && !foreign); // checks image_quiescence_claim_result with image_update_client::check_image_quiescence_claim in fenced_timeout::image_update::original_quiescence_needs_the_exact_claim_before_the_provider_read
}

pub fn check_image_quiescence_source<R>(operation: &str, observed: Option<(&str, R)>) {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_quiescence_source;
    let ghost original = observed;
    let selected = image_quiescence_source(operation, observed);
    let ghost outcome = selected;
    let ghost exact = match outcome {
        Some(saved) => original matches Some((id, value)) && operation@ == id@ && value == saved,
        None => original is None || (original matches Some((id, _)) && id@ != operation@),
    };
    let missing = image_quiescence_source::<u64>("op", None);
    let found = image_quiescence_source("op", Some(("op", 17u64)));
    assert(exact && missing is None && found == Some(17)); // checks image_quiescence_source_result with image_update_client::check_image_quiescence_source in fenced_timeout::image_update::original_quiescence_needs_the_same_recovery_operation
}

pub fn check_image_request_terminal(completed: bool, failed: bool) {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_request_terminal;
    let terminal = image_request_terminal(completed, failed);
    let ghost exact = completed || failed;
    let absent = image_request_terminal(false, false);
    let rolled_back = image_request_terminal(false, true);
    assert((terminal <==> exact) && !absent && rolled_back); // checks image_request_terminal_result with image_update_client::check_image_request_terminal in fenced_timeout::image_update::a_runtime_request_is_terminal_on_either_recorded_outcome
}

pub fn check_image_native_source(
    parent: &str, sandbox: &str,
    binding: cma_operation_runner::fenced_timeout::image_update_rules::PublishedBinding<'_>,
    requested: cma_operation_runner::fenced_timeout::image_update_rules::ReopenBinding<'_>,
) {
    use cma_operation_runner::fenced_timeout::image_update_rules::{image_native_source, ReopenBinding};
    let ghost pin = requested;
    let valid = image_native_source(parent, sandbox, binding, requested);
    let ghost exact = binding.runtime@ == pin.runtime@ && binding.generation == Some(pin.generation)
        && (binding.boot matches Some(boot) && boot@ == pin.boot@) && parent@ == sandbox@;
    let absent = image_native_source(parent, sandbox, binding, ReopenBinding { runtime: "r", generation: 7, boot: "boot" });
    assert((valid <==> exact) && (absent ==> binding.generation == Some(7))); // checks image_native_source_result with image_update_client::check_image_native_source in fenced_timeout::image_update::native_recovery_requires_the_retained_process_and_parent
}

pub fn check_image_native_inspection<S>(
    runtime: &str, sandbox: &str, generation: u64,
    observed: Option<(&str, &str, u64, bool, Option<S>)>,
) {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_native_inspection;
    let ghost original = observed;
    let selected = image_native_inspection(runtime, sandbox, generation, observed);
    let ghost exact = match original {
        Some((handle, parent, actual, running, status)) =>
            if running && handle@ == runtime@ && parent@ == sandbox@ && actual == generation {
                selected == status
            } else { selected is None },
        None => selected is None,
    };
    let missing = image_native_inspection::<u64>("r", "s", 1, None);
    let live = image_native_inspection("r", "s", 1, Some(("r", "s", 1, true, Some(7u64))));
    assert(exact && missing is None && live == Some(7)); // checks image_native_inspection_result with image_update_client::check_image_native_inspection in fenced_timeout::image_update::inspection_accepts_only_the_current_running_source_status
}

pub fn check_image_native_status(expected: &str, boot: &str, pending: bool) {
    use cma_operation_runner::fenced_timeout::image_update_rules::{image_native_status, ImageNativeStatus};
    let next = image_native_status(expected, boot, pending);
    let ghost exact = match next {
        ImageNativeStatus::WrongBoot => expected@ != boot@,
        ImageNativeStatus::Restoring => expected@ == boot@ && pending,
        ImageNativeStatus::VerifyHome => expected@ == boot@ && !pending,
    };
    let ready = image_native_status(boot, boot, false);
    let waiting = image_native_status(boot, boot, true);
    assert(exact && ready is VerifyHome && waiting is Restoring); // checks image_native_status_result with image_update_client::check_image_native_status in fenced_timeout::image_update::recovery_keeps_boot_mismatch_ahead_of_restore_pending
}

pub fn check_image_quiescence_path<T>(recorded: bool, current: Option<bool>, boot: Option<T>) {
    use cma_operation_runner::fenced_timeout::image_update_rules::{image_quiescence_path, ImageQuiescencePath};
    let ghost held = boot;
    let path = image_quiescence_path(recorded, current, boot);
    let ghost outcome = path;
    let ghost exact = match outcome {
        ImageQuiescencePath::Refuse => recorded || (current matches Some(same) && !same),
        ImageQuiescencePath::ReadParent => !recorded && current is None,
        ImageQuiescencePath::Nonexecuting => !recorded && (current matches Some(same) && same) && held is None,
        ImageQuiescencePath::Booted(process) => !recorded && (current matches Some(same) && same) && held == Some(process),
    };
    let prior = image_quiescence_path(true, None, Some(7u64));
    let step = image_quiescence_path(false, None, Some(7u64));
    let booted = image_quiescence_path(false, Some(true), Some(7u64));
    assert(exact && prior is Refuse && step is ReadParent && booted matches ImageQuiescencePath::Booted(7)); // checks image_quiescence_path_result with image_update_client::check_image_quiescence_path in fenced_timeout::image_update::recovery_checks_prior_receipt_before_parent_and_boot
}

pub fn check_image_nonexecuting_verification(
    booted: bool, absent: bool, count: usize, agents: Option<usize>, parent: Option<bool>,
) {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_nonexecuting_verification;
    let step = image_nonexecuting_verification(booted, absent, count, agents, parent);
    let ghost empty = !booted && absent && count == 0;
    let ghost exact = (step is ReadAgents <==> empty && agents is None)
        && (step is ReadParent <==> empty && agents == Some(0) && parent is None)
        && (step is Verify <==> empty && agents == Some(0) && (parent matches Some(same) && same));
    let first = image_nonexecuting_verification(false, true, 0, None, None);
    let second = image_nonexecuting_verification(false, true, 0, Some(0), None);
    let changed = image_nonexecuting_verification(false, true, 0, Some(0), Some(false));
    assert(exact && first is ReadAgents && second is ReadParent && changed is Refuse); // checks image_nonexecuting_verification_result with image_update_client::check_image_nonexecuting_verification in fenced_timeout::image_update::nonexecuting_recovery_reads_agents_before_the_current_parent
}
}
