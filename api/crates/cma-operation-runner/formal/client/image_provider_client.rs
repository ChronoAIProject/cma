use cma_operation_runner::fenced_timeout::image_provider_rules::{
    image_provider_replay, image_provider_replay_scope, ImageProviderReplayLeg, ImageProviderReplayRead,
    ImageProviderReplayStep, image_takeover_original, image_takeover_source,
    image_takeover_recovery, image_takeover_receiver, image_takeover_original_read,
    image_takeover_anchor, ImageTakeoverDispatch, ImageTakeoverHome, ImageTakeoverOriginalRead,
    ImageTakeoverReceiver, ImageTakeoverSource,
};
use cma_operation_runner::fenced_timeout::Confirmed;
use cma_sandbox_domain::{lease::OpExecPhase, runtime_binding::RuntimeBinding};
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
