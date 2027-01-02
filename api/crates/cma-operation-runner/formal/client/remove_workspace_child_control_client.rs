use cma_operation_runner::fenced_timeout::remove_workspace_child_control::{
    removal_child_control_error, RemovalChildControlError, RemovalChildControlFailure,
};
use vstd::prelude::*;

verus! {

pub fn child_control_error_preserves_each_detail_and_conflict() {
    let corrupt = removal_child_control_error(RemovalChildControlFailure::Corrupt(17u64));
    let unavailable = removal_child_control_error(RemovalChildControlFailure::Unavailable(29u64));
    let conflict_0 = removal_child_control_error::<u64>(RemovalChildControlFailure::CreditRestricted);
    let conflict_1 = removal_child_control_error::<u64>(RemovalChildControlFailure::NotFound);
    let conflict_2 = removal_child_control_error::<u64>(RemovalChildControlFailure::StatusConflict);
    let conflict_3 = removal_child_control_error::<u64>(RemovalChildControlFailure::WorkConflict);
    let conflict_4 = removal_child_control_error::<u64>(RemovalChildControlFailure::StopReasonConflict);
    let conflict_5 = removal_child_control_error::<u64>(RemovalChildControlFailure::Conflict);
    let conflict_6 = removal_child_control_error::<u64>(RemovalChildControlFailure::RestartEvidenceRequired);
    let conflict_7 = removal_child_control_error::<u64>(RemovalChildControlFailure::RestartTurnUnsettled);
    let conflict_8 = removal_child_control_error::<u64>(RemovalChildControlFailure::WorktreeRecoveryConflict);
    let conflict_9 = removal_child_control_error::<u64>(RemovalChildControlFailure::LimitReached);
    let ghost exact = corrupt == RemovalChildControlError::Corrupt(17u64)
        && unavailable == RemovalChildControlError::Unavailable(29u64)
        && conflict_0 is Conflict
        && conflict_1 is Conflict
        && conflict_2 is Conflict
        && conflict_3 is Conflict
        && conflict_4 is Conflict
        && conflict_5 is Conflict
        && conflict_6 is Conflict
        && conflict_7 is Conflict
        && conflict_8 is Conflict
        && conflict_9 is Conflict;
    assert(exact); // checks removal_child_control_error_result with remove_workspace_child_control_client::child_control_error_preserves_each_detail_and_conflict in remove_workspace_child_control::child_control_error_preserves_each_detail_and_conflict
}

}
