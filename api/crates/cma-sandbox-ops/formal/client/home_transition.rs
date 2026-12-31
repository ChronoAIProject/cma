use cma_operation_runner::fenced_timeout::Confirmed;
use cma_sandbox_ops::worker::lifecycle::{home_transition_rules::*, image_update_admission::ImageLaunchPermit};

verus! {
pub fn check_retained_transition_read_rule(revision: &str) {
    let expected = ImageLaunchPermit {
        runtime: "runtime", generation: 7, uid: "controller", revision: "41",
        operation: "operation", resume: true, predecessor: None,
    };
    let observed = ImageLaunchPermit {
        runtime: "runtime", generation: 7, uid: "controller", revision,
        operation: "operation", resume: true, predecessor: None,
    };
    let result = retained_transition_read(TransitionPermitStage::Replay, expected, Confirmed::Replayed(Some(observed)));
    assert(result is Authorized <==> revision@ == "41"@); // checks retained_transition_read_rule with check_retained_transition_read_rule in home_transition::retained_permit_readback_preserves_the_original_dispositions
    let result = retained_transition_read(TransitionPermitStage::Fresh, expected, Confirmed::Applied(Some(expected)));
    assert(result is Authorized);
    let result = retained_transition_read(TransitionPermitStage::Fresh, expected, Confirmed::Applied(None));
    assert(result is MissingAfterReservation);
    let result = retained_transition_read(TransitionPermitStage::Replay, expected, Confirmed::Replayed(None));
    assert(result is CustodyLost);
    let result = retained_transition_read(TransitionPermitStage::Fresh, expected, Confirmed::Superseded);
    assert(result is CustodyLost);
}
}
