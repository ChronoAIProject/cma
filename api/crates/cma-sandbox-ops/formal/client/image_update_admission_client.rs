use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use cma_sandbox_ops::rules::RuntimeBindingEvidence;
use cma_sandbox_ops::worker::lifecycle::image_update_admission::*;
use vstd::prelude::*;

verus! {

pub fn check_image_rollback_target_rule<T>(observed: Option<T>) {
    let retained = image_rollback_target(observed);
    assert(observed is None <==> retained == Err(ImageUpdateRefusal::CustodyLost)); // checks image_rollback_target_rule with image_update_admission_client::check_image_rollback_target_rule in native_image_anchor::rollback_admission_checks_the_lease_before_reading_the_target
    assert(match observed { Some(target) => retained == Ok(target), None => retained is Err });
    let present = image_rollback_target(Some(17u64));
    assert(present == Ok(17u64));
    let missing = image_rollback_target::<u64>(None);
    assert(missing == Err(ImageUpdateRefusal::CustodyLost));
}

pub fn check_image_rollback_quiescence_rule<E>(observed: Result<(), E>) {
    let permission = image_rollback_quiescence(observed);
    assert(observed is Err ==> permission == Err(ImageUpdateRefusal::RetryAfterSeconds(1))); // checks image_rollback_quiescence_rule with image_update_admission_client::check_image_rollback_quiescence_rule in native_image_anchor::rollback_admission_checks_the_lease_before_reading_the_target
    assert(permission is Ok <==> observed is Ok);
    let stopped = image_rollback_quiescence::<u64>(Ok(()));
    let pending = image_rollback_quiescence(Err(17u64));
    assert(stopped is Ok && pending == Err(ImageUpdateRefusal::RetryAfterSeconds(1)));
}

pub fn check_image_target_readback_rule(
    admitted: ImageTargetReadback<'_>,
    observed: ImageTargetReadback<'_>,
) {
    let matches = image_target_readback_matches(admitted, observed);
    assert(matches ==> admitted.request_id@ == observed.request_id@); // checks image_target_readback_rule with image_update_admission_client::check_image_target_readback_rule in image_update_admission::target_readback_preserves_every_admitted_field
    let ghost boot_matches = match (admitted.original.boot, observed.original.boot) {
        (Some(left), Some(right)) => left@ == right@,
        (None, None) => true,
        _ => false,
    };
    assert(matches <==> admitted.request_id@ == observed.request_id@
        && admitted.operation_id@ == observed.operation_id@
        && admitted.origin_fence == observed.origin_fence
        && admitted.image@ == observed.image@
        && admitted.generation == observed.generation
        && boot_matches
        && admitted.original.handle@ == observed.original.handle@
        && admitted.original.version@ == observed.original.version@
        && admitted.original.generation == observed.original.generation
        && admitted.original.bound_at@ == observed.original.bound_at@);

    let target = ImageTargetReadback {
        request_id: "request",
        operation_id: "update",
        origin_fence: 19,
        image: "target",
        original: RuntimeBindingEvidence {
            boot: Some("boot"),
            handle: "runtime",
            version: "original",
            generation: Some(6),
            bound_at: "bound",
        },
        generation: 7,
    };
    let exact = image_target_readback_matches(target, target);
    let foreign = image_target_readback_matches(
        target, ImageTargetReadback { generation: 8, ..target },
    );
    assert(exact && !foreign);
}

pub fn check_image_parked_probe_rule<Predecessor>(
    primary: Option<&Predecessor>,
    parked: Option<ImageProbeBinding<'_>>,
) {
    let probe = image_parked_probe(primary, parked);
    assert(probe.is_some() <==> primary is None && parked is Some); // checks image_parked_probe_rule with image_update_admission_client::check_image_parked_probe_rule in image_update_admission::parked_probe_requires_missing_primary_and_keeps_original_binding
    assert(probe is Some ==> probe == parked);
    let parked_binding = ImageProbeBinding { image: "parked", generation: 11 };
    let fallback = image_parked_probe::<Predecessor>(None, Some(parked_binding));
    assert(fallback == Some(parked_binding));
    let stopped = 37u64;
    let no_fallback = image_parked_probe(Some(&stopped), Some(parked_binding));
    assert(no_fallback is None);
}

pub fn check_image_update_leg_admitted_rule(kind: MajorOpKind, phase: OpExecPhase, leg: ImageUpdateLeg) {
    let admitted = image_update_leg_admitted(kind, phase, leg);
    assert(admitted ==> kind is UpdateSandboxImage); // checks image_update_leg_admitted_rule with image_update_admission_client::check_image_update_leg_admitted_rule in image_update_admission::image_update_requires_the_right_leg_and_operation
    assert(admitted ==> ((leg is Target && phase is Executing) || (leg is Rollback && phase is FencingRollback)));
    let target = image_update_leg_admitted(MajorOpKind::UpdateSandboxImage, OpExecPhase::Executing, ImageUpdateLeg::Target);
    let rollback = image_update_leg_admitted(MajorOpKind::UpdateSandboxImage, OpExecPhase::FencingRollback, ImageUpdateLeg::Rollback);
    let wrong = image_update_leg_admitted(MajorOpKind::ReviveSandbox, OpExecPhase::Executing, ImageUpdateLeg::Target);
    assert(target && rollback && !wrong);
}

pub fn check_image_boot_leg_rule(kind: MajorOpKind, phase: OpExecPhase) {
    let leg = image_boot_leg(kind, phase);
    assert(!(kind is UpdateSandboxImage) ==> leg.is_none()); // checks image_boot_leg_rule with image_update_admission_client::check_image_boot_leg_rule in image_update_admission::boot_selects_the_numbered_image_leg
    assert(kind is UpdateSandboxImage && phase is Executing ==> leg == Some(ImageUpdateLeg::Target));
    assert(kind is UpdateSandboxImage && phase is FencingRollback ==> leg == Some(ImageUpdateLeg::Rollback));
    let target = image_boot_leg(MajorOpKind::UpdateSandboxImage, OpExecPhase::Executing);
    let anchor = image_boot_leg(MajorOpKind::UpdateSandboxImage, OpExecPhase::FencingRollback);
    let other = image_boot_leg(MajorOpKind::ReviveSandbox, OpExecPhase::Executing);
    assert(target == Some(ImageUpdateLeg::Target));
    assert(anchor == Some(ImageUpdateLeg::Rollback));
    assert(other.is_none());
}

pub fn check_image_launch_permit_rule(
    admitted: Option<ImageLaunchPermit>, read: ImageLaunchPermitRead,
) {
    let matched = image_launch_permit_current(admitted, read);
    if let ImageLaunchPermitRead::Live(observed) = read {
        assert(matched ==> admitted.is_some() && observed.is_some()); // checks image_launch_permit_rule with image_update_admission_client::check_image_launch_permit_rule in image_update_admission::launch_permit_requires_exact_live_or_present_replay
        assert(matched ==> admitted.unwrap().revision@ == observed.unwrap().revision@);
    }
    let permit = ImageLaunchPermit {
        runtime: "runtime",
        generation: 7,
        uid: "controller",
        revision: "4",
        operation: "update",
        resume: true,
        predecessor: Some(ImagePermitPredecessor {
            uid: "controller",
            revision: "4",
            digest: "request",
            home: "home",
            image: "original",
            generation: 6,
            journal_recovery: false,
        }),
    };
    let exact = image_launch_permit_current(Some(permit), ImageLaunchPermitRead::Live(Some(permit)));
    let missing_live = image_launch_permit_current(Some(permit), ImageLaunchPermitRead::Live(None));
    let missing_replay = image_launch_permit_current(Some(permit), ImageLaunchPermitRead::Replay(None));
    let missing_admission = image_launch_permit_current(None, ImageLaunchPermitRead::Replay(Some(permit)));
    let removed_source = ImageLaunchPermit { predecessor: None, ..permit };
    let different_source = image_launch_permit_current(Some(permit), ImageLaunchPermitRead::Replay(Some(removed_source)));
    assert(exact && !missing_live && missing_replay && !missing_admission && !different_source);
}

pub fn check_image_update_refusal_rule(fault: ImageUpdateFault) {
    let refusal = image_update_refusal(fault);
    assert(fault is Unavailable ==> refusal == ImageUpdateRefusal::RetryAfterSeconds(1)); // checks image_update_refusal_rule with image_update_admission_client::check_image_update_refusal_rule in image_update_admission::image_update_refusal_preserves_custody_and_retry_delay
    assert((refusal is CustodyLost) <==> (fault is LostCustody));
    let retry = image_update_refusal(ImageUpdateFault::Unavailable);
    let lost = image_update_refusal(ImageUpdateFault::LostCustody);
    let fatal = image_update_refusal(ImageUpdateFault::Other);
    assert(retry == ImageUpdateRefusal::RetryAfterSeconds(1));
    assert(lost == ImageUpdateRefusal::CustodyLost);
    assert(fatal == ImageUpdateRefusal::Fatal);
}

pub fn check_image_update_confirmation_rule(observed: ImageUpdateConfirmation<u64>) {
    let accepted = image_update_confirmed(observed);
    assert(match observed { ImageUpdateConfirmation::Replayed(value) => accepted == Some(value), _ => true }); // checks image_update_confirmation_rule with image_update_admission_client::check_image_update_confirmation_rule in image_update_admission::confirmation_preserves_exact_values_and_absence
    assert(match observed {
        ImageUpdateConfirmation::Applied(value) => accepted == Some(value),
        _ => true,
    });
    assert((observed is StaleFence || observed is Superseded) <==> accepted.is_none());
    let empty = image_update_confirmed(ImageUpdateConfirmation::Replayed(None::<u64>));
    let stale = image_update_confirmed(ImageUpdateConfirmation::<u64>::StaleFence);
    assert(empty == Some(None));
    assert(stale.is_none());
}

pub fn check_image_rollback_finality_rule(
    allocation: bool, admitted: ImageRollbackIdentity<'_>, finality: ImageRollbackIdentity<'_>,
) {
    let current = image_rollback_finality_current(allocation, admitted, finality);
    assert(current ==> finality.origin_fence == admitted.origin_fence); // checks image_rollback_finality_rule with image_update_admission_client::check_image_rollback_finality_rule in image_update_admission::rollback_finality_requires_the_admitted_allocation_identity
    assert(current ==> allocation && finality.operation_id@ == admitted.operation_id@);
    assert(current ==> finality.target_generation == admitted.target_generation);
    let exact = image_rollback_finality_current(true, admitted, admitted);
    let wrong_target = image_rollback_finality_current(false, admitted, admitted);
    assert(exact && !wrong_target);
}

pub fn check_image_resume_scope_rule(
    generation: u64, image: Option<&str>, home: Option<&str>,
    observed_generation: u64, observed_image: &str, observed_home: &str,
) {
    let matches = image_resume_scope_matches(generation, image, home, observed_generation, observed_image, observed_home);
    assert(matches ==> generation == observed_generation); // checks image_resume_scope_rule with image_update_admission_client::check_image_resume_scope_rule in image_update_admission::resume_scope_requires_generation_image_and_home
    assert(matches ==> image.is_some() && home.is_some());
    assert(matches ==> image.unwrap()@ == observed_image@ && home.unwrap()@ == observed_home@);
    let current = image_resume_scope_matches(7, Some(observed_image), Some(observed_home), 7, observed_image, observed_home);
    let missing = image_resume_scope_matches(7, Some(observed_image), None, 7, observed_image, observed_home);
    assert(current && !missing);
}

pub fn check_image_resume_transition_rule(uid: &str, revision: &str, observed_uid: &str, observed_revision: &str) {
    let matches = image_resume_transition_matches(uid, revision, observed_uid, observed_revision);
    assert(matches ==> revision@ == observed_revision@); // checks image_resume_transition_rule with image_update_admission_client::check_image_resume_transition_rule in image_update_admission::resume_transition_requires_the_original_provider_revision
    assert(matches ==> uid@ == observed_uid@);
    let exact = image_resume_transition_matches(uid, revision, uid, revision);
    assert(exact);
    proof {
        reveal_strlit("pod-a");
        reveal_strlit("pod-b");
        reveal_strlit("7");
        reveal_strlit("8");
    }
    let other_uid = image_resume_transition_matches("pod-a", "7", "pod-b", "7");
    let other_revision = image_resume_transition_matches("pod-a", "7", "pod-a", "8");
    assert(!other_uid && !other_revision);
}

pub fn check_image_unlaunched_source_rule(
    phase: OpExecPhase, target: ImageProbeBinding<'_>, original: &str, leg: ImageStoppedRollback,
) {
    let source = image_unlaunched_source(phase, target, original, Some(leg));
    let ghost exact_generation = match source {
        Some(plan) => plan.primary_override.is_some() <==> leg.suspended_generation == target.generation,
        None => true,
    };
    assert(exact_generation); // checks image_unlaunched_source_rule with image_update_admission_client::check_image_unlaunched_source_rule in image_update_admission::unlaunched_source_requires_the_exact_stopped_generation
    assert(match source {
        Some(plan) => phase is FencingRollback && match plan.parked_fallback {
            Some(parked) => parked.generation == leg.parked_generation && parked.image@ == original@,
            None => false,
        },
        None => phase is Executing,
    });
    let leg = ImageStoppedRollback { suspended_generation: 7, parked_generation: 11 };
    let admitted = ImageProbeBinding { image: "updated", generation: 7 };
    let other = ImageProbeBinding { image: "updated", generation: 8 };
    let exact = image_unlaunched_source(OpExecPhase::FencingRollback, admitted, "original", Some(leg));
    let original_only = image_unlaunched_source(OpExecPhase::FencingRollback, other, "original", Some(leg));
    let refused = image_unlaunched_source(OpExecPhase::Executing, admitted, "original", Some(leg));
    let no_fallback = image_unlaunched_source(OpExecPhase::Executing, admitted, "original", None);
    assert(exact.is_some() && exact.unwrap().primary_override == Some(admitted));
    assert(original_only.is_some() && original_only.unwrap().primary_override.is_none());
    assert(refused.is_none());
    assert(no_fallback.is_some() && no_fallback.unwrap().parked_fallback.is_none());
}

pub fn check_nonexecuting_suspend_refusal_rule(stale_fence: bool) {
    let refusal = nonexecuting_suspend_refusal(stale_fence);
    assert(!stale_fence ==> refusal == ImageUpdateRefusal::RetryAfterSeconds(1)); // checks nonexecuting_suspend_refusal_rule with image_update_admission_client::check_nonexecuting_suspend_refusal_rule in image_update_admission::nonexecuting_suspend_retries_except_on_a_stale_fence
    assert(stale_fence ==> refusal is CustodyLost);
    let stale = nonexecuting_suspend_refusal(true);
    let rejected = nonexecuting_suspend_refusal(false);
    assert(stale is CustodyLost && rejected == ImageUpdateRefusal::RetryAfterSeconds(1));
}

pub fn check_image_permit_preparation_rule(
    observed: ImagePermitObservation<u8, u8>, prior: Option<u8>,
) {
    let result = image_permit_preparation(observed, prior);
    let ghost correct_replay = match result {
        Ok(ImagePermitPreparation::Replay(permit)) => observed is SpecDrift && prior == Some(permit),
        _ => true,
    };
    assert(correct_replay); // checks image_permit_preparation_rule with image_update_admission_client::check_image_permit_preparation_rule in image_update_admission::permit_preparation_replays_only_admitted_spec_drift
    assert(match result {
        Ok(ImagePermitPreparation::Prepared(transition, retained)) =>
            observed == ImagePermitObservation::Prepared(transition) && retained == prior,
        Err(error) => observed == ImagePermitObservation::Refused(error)
            || (observed == ImagePermitObservation::SpecDrift(error) && prior.is_none()),
        _ => true,
    });
    let prepared = image_permit_preparation(ImagePermitObservation::<u8, u8>::Prepared(3), Some(5u8));
    let replay = image_permit_preparation(ImagePermitObservation::<u8, u8>::SpecDrift(7), Some(5u8));
    let missing = image_permit_preparation(ImagePermitObservation::<u8, u8>::SpecDrift(7), None::<u8>);
    let refused = image_permit_preparation(ImagePermitObservation::<u8, u8>::Refused(9), Some(5u8));
    assert(prepared == Ok(ImagePermitPreparation::Prepared(3, Some(5))));
    assert(replay == Ok(ImagePermitPreparation::Replay(5)));
    assert(missing == Err(7) && refused == Err(9));
}

pub fn check_image_suspend_replay_verification_rule(permit: Option<&u64>) {
    let route = image_suspend_replay_verification(permit);
    assert((route is VerifyStopped) ==> permit.is_some()); // checks image_suspend_replay_verification_rule with image_update_admission_client::check_image_suspend_replay_verification_rule in image_update_admission::suspension_replay_requires_a_stored_permit_and_confirmed_stop
    assert(permit.is_some() ==> route is VerifyStopped);
    let stored = 71u64;
    let present = image_suspend_replay_verification(Some(&stored));
    let absent = image_suspend_replay_verification(None::<&u64>);
    assert(present is VerifyStopped && absent is Skip);
}

pub fn check_image_suspend_replay_rule(observed: Option<Result<(), u8>>) {
    let confirmed = image_suspend_replay_confirmed(observed);
    assert(confirmed ==> observed.is_some() && observed.unwrap() is Ok); // checks image_suspend_replay_rule with image_update_admission_client::check_image_suspend_replay_rule in image_update_admission::suspension_replay_requires_a_stored_permit_and_confirmed_stop
    let stopped = image_suspend_replay_confirmed(Some(Ok::<(), u8>(())));
    let unavailable = image_suspend_replay_confirmed(Some(Err(9u8)));
    let unread = image_suspend_replay_confirmed(None::<Result<(), u8>>);
    assert(stopped && !unavailable && !unread);
}

pub fn check_image_anchor_reservation_rule(read: Option<u8>) {
    let route = image_anchor_reservation(read);
    let ghost exact_route = match read {
        Some(value) => route == AnchorReservation::Existing(value),
        None => route == AnchorReservation::StopSource,
    };
    assert(exact_route); // checks image_anchor_reservation_rule with image_update_admission_client::check_image_anchor_reservation_rule in native_image_anchor::anchor_reservation_uses_only_the_confirmed_stopped_source
}

pub fn check_image_rollback_stopped_source_rule(
    observed: ImageStoppedSource<u64>, original: u8, target: u8,
) {
    let selected = image_rollback_stopped_source(observed, original, target);
    let ghost exact_source = match observed {
        ImageStoppedSource::Original(closed) => selected == (original, closed),
        ImageStoppedSource::Target(closed) => selected == (target, Some(closed)),
    };
    assert(exact_source); // checks image_rollback_stopped_source_rule with image_update_admission_client::check_image_rollback_stopped_source_rule in native_image_anchor::anchor_reservation_uses_only_the_confirmed_stopped_source
}

pub fn check_image_anchor_source_rule(suspended_generation: u64, original: (u64, u8), target: u8) {
    let source = image_anchor_source(suspended_generation, original, target);
    assert(suspended_generation == original.0 ==> source == original.1); // checks image_anchor_source_rule with image_update_admission_client::check_image_anchor_source_rule in image_update_admission::anchor_source_preserves_the_selected_request
    assert(suspended_generation != original.0 ==> source == target);
    let owner = image_anchor_source(7, (7, 11u8), 23u8);
    let prior = image_anchor_source(6, (7, 11u8), 23u8);
    let later = image_anchor_source(8, (7, 11u8), 23u8);
    assert(owner == 11u8 && prior == 23u8 && later == 23u8);
}

} // verus!
