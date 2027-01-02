use cma_operation_runner::fenced_timeout::image_provider_rules::{
    image_provider_replay, image_provider_replay_scope, ImageProviderReplayLeg, ImageProviderReplayRead,
    ImageProviderReplayStep, image_takeover_original, image_takeover_source,
    image_boot_admission, image_boot_observation, image_launch_permit, image_stopped_read,
    image_stopped_identity, image_physical_stop, image_rollback_authority, image_reopen_authority,
    image_reopen_context, image_reopen_dispatch, image_reopen_lease, image_reopen_material, ImageBootObservation,
    ImageBootStep, ImageStoppedRead, ImageStoppedStep, ImageStoppedIdentity, ImageReopenAttempt,
    ImageCredentialAuthority, ImageCredentialSource, ImageReopenMaterialRead, ImageReopenMaterialStep,
    image_credential_source_matches, image_credential_source_view,
    image_optional_credential_authority_matches, image_optional_credential_authority_view,
    image_takeover_recovery, image_takeover_receiver, image_takeover_original_read,
    image_takeover_anchor, ImageTakeoverDispatch, ImageTakeoverHome, ImageTakeoverOriginalRead,
    ImageTakeoverReceiver, ImageTakeoverSource,
};
use cma_operation_runner::fenced_timeout::image_update_rules::PermitPin;
use cma_operation_runner::fenced_timeout::{Confirmed, OperationContext};
use cma_sandbox_domain::{lease::{lease_facts, ActiveOpLease, OpExecPhase}, runtime_binding::RuntimeBinding};
use vstd::prelude::*;

verus! {

pub fn replay_reads_the_anchor_before_the_rollback_target(permit: u64) {
    let executing = image_provider_replay::<u64>(ImageProviderReplayRead::Start(OpExecPhase::Executing));
    let rollback = image_provider_replay::<u64>(ImageProviderReplayRead::Start(OpExecPhase::FencingRollback));
    let absent = image_provider_replay::<u64>(ImageProviderReplayRead::AnchorReservation { present: false });
    let held = image_provider_replay::<u64>(ImageProviderReplayRead::AnchorReservation { present: true });
    let unconfirmed = image_provider_replay::<u64>(ImageProviderReplayRead::AnchorPermit(Confirmed::Superseded));
    let anchor = image_provider_replay(ImageProviderReplayRead::AnchorPermit(Confirmed::Replayed(Some(permit))));
    let target = image_provider_replay(ImageProviderReplayRead::TargetPermit(Confirmed::Applied(Some(permit))));
    let missing = image_provider_replay::<u64>(ImageProviderReplayRead::TargetPermit(Confirmed::Applied(None)));
    let ghost exact = executing is ReadExecutingTarget && rollback is ReadAnchorReservation
        && absent is ReadRollbackTarget && held is ReadAnchorPermit && unconfirmed is ReadRollbackTarget
        && anchor == ImageProviderReplayStep::Done(Some((ImageProviderReplayLeg::Anchor, permit)))
        && target == ImageProviderReplayStep::Done(Some((ImageProviderReplayLeg::Target, permit)))
        && missing == ImageProviderReplayStep::Done(None);
    assert(exact); // checks image_provider_replay_result with image_provider_client::replay_reads_the_anchor_before_the_rollback_target in fenced_timeout::image_provider::rollback_replay_preserves_anchor_priority_and_exact_permit
}

pub fn replay_returns_only_the_permit_of_the_exact_effect(permit: &u64) {
    let anchor = image_provider_replay_scope(Some(("anchor", permit)), "anchor");
    let target = image_provider_replay_scope(Some(("anchor", permit)), "target");
    let missing = image_provider_replay_scope::<u64>(None, "anchor");
    assert("anchor"@ != "target"@) by (compute);
    assert(anchor == Some(permit) && target is None && missing is None); // checks image_provider_replay_scope_result with image_provider_client::replay_returns_only_the_permit_of_the_exact_effect in fenced_timeout::image_provider::permit_replay_rejects_another_effect_key
}

}

verus! {

pub fn takeover_checks_the_original_binding(original: &RuntimeBinding) {
    let admitted = image_takeover_original(Some(original), original);
    let absent = image_takeover_original(None, original);
    assert(admitted && !absent); // checks image_takeover_original_result with image_provider_client::takeover_checks_the_original_binding in fenced_timeout::image_provider::takeover_checks_the_original_binding
}

pub fn takeover_only_inspects_recovery_after_the_original_is_suspended(original: &RuntimeBinding) {
    let suspended = image_takeover_source(None, Some(original), original);
    assert(suspended is ReadRecovery); // checks image_takeover_source_result with image_provider_client::takeover_only_inspects_recovery_after_the_original_is_suspended in fenced_timeout::image_provider::takeover_checks_the_original_binding
    let live = image_takeover_source(Some(original), Some(original), original);
    assert(!(live is ReadRecovery));
    assert((live is Original) == (original.boot_id matches Some(boot) && boot@.len() != 0));
}

pub fn takeover_requires_a_successful_recovery_read() {
    let absent = image_takeover_recovery::<u8>(None);
    let refused = image_takeover_recovery(Some(Err(9u8)));
    let valid = image_takeover_recovery::<u8>(Some(Ok(())));
    assert(valid && !absent && !refused); // checks image_takeover_recovery_result with image_provider_client::takeover_requires_a_successful_recovery_read in fenced_timeout::image_provider::takeover_checks_the_original_binding
}

pub fn takeover_needs_exact_home_and_new_boot(original: &RuntimeBinding, boot: &str)
    requires !(original.boot_id matches Some(prior) && prior@ == boot@),
{
    let dispatch = ImageTakeoverDispatch {
        handle: original.runtime_id.as_str(), sandbox: "sandbox", home: "home", boot, generation: 11,
    };
    let before = image_takeover_receiver(true, original, "sandbox", Some(11), &dispatch, ImageTakeoverHome::Unread);
    let good = image_takeover_receiver(true, original, "sandbox", Some(11), &dispatch, ImageTakeoverHome::Observed(Some("home")));
    let wrong_gen = image_takeover_receiver(true, original, "sandbox", Some(10), &dispatch, ImageTakeoverHome::Observed(Some("home")));
    let missing = image_takeover_receiver(true, original, "sandbox", Some(11), &dispatch, ImageTakeoverHome::Observed(None));
    assert(before is ReadHome && good is Grant && wrong_gen is Refused && missing is Refused); // checks image_takeover_receiver_result with image_provider_client::takeover_needs_exact_home_and_new_boot in fenced_timeout::image_provider::takeover_needs_exact_home_and_new_boot
}

pub fn takeover_requires_a_replayed_absence() {
    let replayed = image_takeover_original_read::<u8>(ImageTakeoverOriginalRead::Launch(Confirmed::Replayed(None)));
    let applied = image_takeover_original_read::<u8>(ImageTakeoverOriginalRead::Launch(Confirmed::Applied(None)));
    let anchored = image_takeover_original_read(ImageTakeoverOriginalRead::Anchor(Some(17u8)));
    let empty = image_takeover_original_read::<u8>(ImageTakeoverOriginalRead::Anchor(None));
    assert(replayed && empty && !applied && !anchored); // checks image_takeover_original_read_result with image_provider_client::takeover_requires_a_replayed_absence in fenced_timeout::image_provider::takeover_requires_a_replayed_absence
}

pub fn takeover_preserves_the_exact_anchor_deadline(deadline: u64) {
    let matching = image_takeover_anchor(7, Some((7, deadline)));
    let stale = image_takeover_anchor(7, Some((8, deadline)));
    let absent = image_takeover_anchor::<u64>(7, None);
    assert(matching == Some(deadline) && stale is None && absent is None); // checks image_takeover_anchor_result with image_provider_client::takeover_preserves_the_exact_anchor_deadline in fenced_timeout::image_provider::takeover_requires_a_replayed_absence
}

}

verus! {

pub fn boot_uses_original_home_and_predecessor(home: u64, predecessor: u64) {
    let plan = image_boot_admission::<_, _, u8>(Some(Ok(home)), Some(predecessor), OpExecPhase::FencingRollback);
    let broken = image_boot_admission::<u64, _, _>(Some(Err(7u8)), Some(predecessor), OpExecPhase::Executing);
    let missing = image_boot_admission::<_, u64, u8>(Some(Ok(home)), None, OpExecPhase::Executing);
    assert(plan == Some((home, predecessor, ImageProviderReplayLeg::Anchor)) && broken is None && missing is None); // checks image_boot_admission_result with image_provider_client::boot_uses_original_home_and_predecessor in fenced_timeout::image_provider::boot_rejects_bad_home_and_preserves_status_refusal
}

pub fn replay_must_have_the_retained_permit(permit: PermitPin) {
    let missing = image_launch_permit(None, Some(permit));
    let no_replay = image_launch_permit(Some(permit), None);
    let exact = image_launch_permit(Some(permit), Some(permit));
    assert(!missing && no_replay && exact); // checks image_launch_permit_result with image_provider_client::replay_must_have_the_retained_permit in fenced_timeout::image_provider::launch_checks_the_original_permit_and_missing_replay
}

pub fn boot_rejects_the_wrong_handle_and_preserves_validation_error(handle: &str, other: &str, error: u64)
    requires handle@ != other@,
{
    let wrong = image_boot_observation::<u64>(ImageBootObservation::Handle { requested: handle, returned: other });
    let matched = image_boot_observation::<u64>(ImageBootObservation::Handle { requested: handle, returned: handle });
    let invalid = image_boot_observation(ImageBootObservation::Status {
        validation: Err(error), installation_ready: false, restore_pending: true,
        previous_boot: Some("old"), observed_boot: "old",
    });
    assert(wrong is Refused && matched is ReadStatus && invalid == ImageBootStep::InvalidStatus(error)); // checks image_boot_observation_result with image_provider_client::boot_rejects_the_wrong_handle_and_preserves_validation_error in fenced_timeout::image_provider::boot_rejects_bad_home_and_preserves_status_refusal
}

pub fn rollback_no_launch_proof_requires_exact_readback(provider: u64) {
    let admitted = image_stopped_read::<u64>(ImageStoppedRead::Admission {
        phase: OpExecPhase::Executing, rollback_generation: Some(10), target_generation: 10,
    });
    let target = image_stopped_read::<u64>(ImageStoppedRead::Admission {
        phase: OpExecPhase::FencingRollback, rollback_generation: Some(10), target_generation: 10,
    });
    let parked = image_stopped_read::<u64>(ImageStoppedRead::Source { observed: None, rollback: true });
    let read = image_stopped_read(ImageStoppedRead::Parked(Some(provider)));
    let found = image_stopped_read(ImageStoppedRead::Retained { observed: provider, admission_matches: true });
    let changed = image_stopped_read(ImageStoppedRead::Retained { observed: provider, admission_matches: false });
    let ghost exact = admitted == ImageStoppedStep::Done::<u64>(None)
        && target is ReadTarget && parked is ReadParked
        && read == ImageStoppedStep::ReadAdmission(provider)
        && found == ImageStoppedStep::Done(Some(provider))
        && changed == ImageStoppedStep::Done(None);
    assert(exact); // checks image_stopped_read_result with image_provider_client::rollback_no_launch_proof_requires_exact_readback in fenced_timeout::image_provider::rollback_requires_physical_and_exact_retained_evidence
}

pub fn rollback_stopped_provider_requires_an_exact_version(version: &str)
    requires version@.len() > 0,
{
    let observed = ImageStoppedIdentity { uid: "uid", home: "home", generation: 7, image: "image", version };
    let exact = image_stopped_identity(Some("uid"), Some("home"), 7, Some("image"), &observed);
    let no_uid = image_stopped_identity(None, Some("home"), 7, Some("image"), &observed);
    let wrong_generation = image_stopped_identity(Some("uid"), Some("home"), 8, Some("image"), &observed);
    assert(exact && !no_uid && !wrong_generation); // checks image_stopped_identity_result with image_provider_client::rollback_stopped_provider_requires_an_exact_version in fenced_timeout::image_provider::rollback_requires_physical_and_exact_retained_evidence
}

pub fn rollback_requires_a_positive_provider_stop() {
    let stopped = image_physical_stop::<u64>(Ok(()));
    let refused = image_physical_stop(Err(9u64));
    assert(stopped && !refused); // checks image_physical_stop_result with image_provider_client::rollback_requires_a_positive_provider_stop in fenced_timeout::image_provider::rollback_requires_physical_and_exact_retained_evidence
}

pub fn rollback_authority_is_bound_to_the_original_fence(operation: &str) {
    let exact = image_rollback_authority(true, operation, 10, 21, operation, 10, 21);
    let stale = image_rollback_authority(true, operation, 10, 21, operation, 9, 21);
    let unbound = image_rollback_authority(false, operation, 10, 21, operation, 10, 21);
    assert(exact && !stale && !unbound); // checks image_rollback_authority_result with image_provider_client::rollback_authority_is_bound_to_the_original_fence in fenced_timeout::image_provider::rollback_requires_physical_and_exact_retained_evidence
}

pub fn reopen_keeps_the_credential_and_deadline(credential: u64, deadline: i64) {
    let good = image_reopen_authority::<_, u64>(Some(credential), None, ImageReopenAttempt::Rollback(deadline));
    let pending = image_reopen_authority(Some(credential), Some(credential), ImageReopenAttempt::Target(deadline));
    let revive = image_reopen_authority::<_, u64>(Some(credential), None, ImageReopenAttempt::Revive);
    assert(good == Some((credential, deadline)) && pending is None && revive is None); // checks image_reopen_authority_result with image_provider_client::reopen_keeps_the_credential_and_deadline in fenced_timeout::image_provider::reopen_checks_credential_lease_and_dispatch_in_order
}

pub fn reopen_checks_credential_source_before_connection() {
    let authority = ImageCredentialAuthority {
        generation: 7, provider_key_id: "key", provider_state_version: 9,
        issued_at: "issued", expires_at: "expiry", grant_fingerprint: "grant",
    };
    let source = ImageCredentialSource::Managed;
    let identity = image_reopen_material(ImageReopenMaterialRead::Identity {
        sandbox: ("sandbox", "sandbox"), owner: ("owner", "owner"),
        source: (source, source), authority: (authority, authority),
    });
    let rejected = image_reopen_material(ImageReopenMaterialRead::Source(false));
    let valid = image_reopen_material(ImageReopenMaterialRead::Source(true));
    let route = image_reopen_material(ImageReopenMaterialRead::Connection(false));
    assert(identity is CheckSource && rejected == ImageReopenMaterialStep::Done(false) && valid is CheckConnection && route == ImageReopenMaterialStep::Done(false)); // checks image_reopen_material_result with image_provider_client::reopen_checks_credential_source_before_connection in fenced_timeout::image_provider::reopen_checks_credential_lease_and_dispatch_in_order
}

pub fn reopen_requires_time_strictly_before_expiry(lease: &ActiveOpLease)
    requires lease_facts(lease).5 == 10,
{
    let earlier = image_reopen_lease(Some(lease), lease, 9);
    let equal = image_reopen_lease(Some(lease), lease, 10);
    let absent = image_reopen_lease(None, lease, 9);
    assert(earlier && !equal && !absent); // checks image_reopen_lease_result with image_provider_client::reopen_requires_time_strictly_before_expiry in fenced_timeout::image_provider::reopen_checks_credential_lease_and_dispatch_in_order
}

pub fn reopen_requires_confirmed_dispatch() {
    let applied = image_reopen_dispatch(Confirmed::Applied(()));
    let replayed = image_reopen_dispatch(Confirmed::Replayed(()));
    let stale = image_reopen_dispatch(Confirmed::StaleFence);
    let newer = image_reopen_dispatch(Confirmed::Superseded);
    assert(applied && replayed && !stale && !newer); // checks image_reopen_dispatch_result with image_provider_client::reopen_requires_confirmed_dispatch in fenced_timeout::image_provider::reopen_checks_credential_lease_and_dispatch_in_order
}

}


verus! {

pub fn receipt_requires_exact_attempt_and_custody(expected: &OperationContext, displaced: &OperationContext)
    requires expected.attempt != displaced.attempt,
{
    let current = image_reopen_context(expected, expected);
    let stale = image_reopen_context(expected, displaced);
    assert(current && !stale); // checks image_reopen_context_result with image_provider_client::receipt_requires_exact_attempt_and_custody in fenced_timeout::image_provider::receipt_matches_the_complete_normalized_context
}

pub fn compare_exact_image_credential_sources(left: ImageCredentialSource, right: ImageCredentialSource) {
    let same = image_credential_source_matches(left, right);
    let managed = image_credential_source_matches(ImageCredentialSource::Managed, ImageCredentialSource::Managed);
    let absent_endpoint = image_credential_source_matches(
        ImageCredentialSource::Binding { id: "binding", endpoint: None },
        ImageCredentialSource::Binding { id: "binding", endpoint: Some("") },
    );
    assert((same <==> image_credential_source_view(left) == image_credential_source_view(right)) && managed && !absent_endpoint); // checks image_credential_source_matches_result with image_provider_client::compare_exact_image_credential_sources in fenced_timeout::image_provider::credential_source_and_optional_authority_compare_every_coordinate
}

pub fn compare_exact_optional_image_credential_authority(
    left: Option<ImageCredentialAuthority>,
    right: Option<ImageCredentialAuthority>,
) {
    let same = image_optional_credential_authority_matches(left, right);
    let empty = image_optional_credential_authority_matches(None, None);
    let one = ImageCredentialAuthority {
        generation: 3,
        provider_key_id: "first",
        provider_state_version: 4,
        issued_at: "issued",
        expires_at: "expires",
        grant_fingerprint: "grant",
    };
    let present = image_optional_credential_authority_matches(Some(one), None);
    let equal = image_optional_credential_authority_matches(Some(one), Some(one));
    assert((same <==> image_optional_credential_authority_view(left) == image_optional_credential_authority_view(right)) && empty && equal && !present); // checks image_optional_credential_authority_matches_result with image_provider_client::compare_exact_optional_image_credential_authority in fenced_timeout::image_provider::credential_source_and_optional_authority_compare_every_coordinate
}

}
