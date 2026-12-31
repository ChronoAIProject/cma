//! Qualify the exact permit returned by retained Home transition persistence.

use cma_operation_runner::fenced_timeout::Confirmed;

use super::image_update_admission::{
    image_launch_permit_current, ImageLaunchPermit, ImageLaunchPermitRead,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_transition_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum TransitionPermitStage {
    Replay,
    Fresh,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TransitionPermitResult {
    Authorized,
    CustodyLost,
    MissingAfterReservation,
}

// Rule — A committed read must preserve the exact proposed permit. Only fresh reservation with a confirmed missing permit reports missing evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_transition_read_rule(stage, expected, observed, result)))]
pub fn retained_transition_read(
    stage: TransitionPermitStage,
    expected: ImageLaunchPermit<'_>,
    observed: Confirmed<Option<ImageLaunchPermit<'_>>>,
) -> TransitionPermitResult {
    match observed {
        Confirmed::Applied(Some(actual)) | Confirmed::Replayed(Some(actual)) => {
            if image_launch_permit_current(
                Some(expected),
                ImageLaunchPermitRead::Live(Some(actual)),
            ) {
                TransitionPermitResult::Authorized
            } else {
                TransitionPermitResult::CustodyLost
            }
        }
        Confirmed::Applied(None) | Confirmed::Replayed(None) => match stage {
            TransitionPermitStage::Fresh => TransitionPermitResult::MissingAfterReservation,
            TransitionPermitStage::Replay => TransitionPermitResult::CustodyLost,
        },
        Confirmed::StaleFence | Confirmed::Superseded => TransitionPermitResult::CustodyLost,
    }
}
