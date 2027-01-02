//! Activation decisions that protect an existing selected lane.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("selected_lane_policy_spec.rs");

/// The required relationship to the lane's recorded default.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaneActivationSelection {
    Selected,
    DisabledOutsideSelection,
    Refused,
}

/// Rule — Fence the selected target, or a nonselected target held at zero by the operator.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures lane_activation_selection_rule(selected, operator_replicas, target_replicas, result),
))]
pub fn plan_lane_activation_selection(
    selected: Option<bool>,
    operator_replicas: Option<u32>,
    target_replicas: u32,
) -> LaneActivationSelection {
    match selected {
        Some(true) => LaneActivationSelection::Selected,
        Some(false) if operator_replicas == Some(0) && target_replicas == 0 => {
            LaneActivationSelection::DisabledOutsideSelection
        }
        _ => LaneActivationSelection::Refused,
    }
}

/// Rule — The activation fence write succeeds only when MongoDB matched a lane.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures lane_activation_write_rule(matched, result),
))]
pub fn lane_activation_write_matched(matched: u64) -> bool {
    matched != 0
}
