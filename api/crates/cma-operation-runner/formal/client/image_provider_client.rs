use cma_operation_runner::fenced_timeout::image_provider_rules::{
    image_provider_replay, image_provider_replay_scope, ImageProviderReplayLeg, ImageProviderReplayRead,
    ImageProviderReplayStep,
};
use cma_operation_runner::fenced_timeout::Confirmed;
use cma_sandbox_domain::lease::OpExecPhase;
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
