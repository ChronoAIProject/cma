use cma_operation_runner::fenced_timeout::remove_workspace_child_control::{
    RemovalChildControlError, RemovalChildControlFailure, removal_child_control_error,
};

#[test]
fn child_control_error_preserves_each_detail_and_conflict() {
    let corrupt = String::from("original malformed Agent record");
    let unavailable = String::from("original interrupted store read");
    assert_eq!(
        removal_child_control_error(RemovalChildControlFailure::Corrupt(corrupt.clone())),
        RemovalChildControlError::Corrupt(corrupt),
    );
    assert_eq!(
        removal_child_control_error(RemovalChildControlFailure::Unavailable(unavailable.clone())),
        RemovalChildControlError::Unavailable(unavailable),
    );

    for failure in [
        RemovalChildControlFailure::CreditRestricted,
        RemovalChildControlFailure::NotFound,
        RemovalChildControlFailure::StatusConflict,
        RemovalChildControlFailure::WorkConflict,
        RemovalChildControlFailure::StopReasonConflict,
        RemovalChildControlFailure::Conflict,
        RemovalChildControlFailure::RestartEvidenceRequired,
        RemovalChildControlFailure::RestartTurnUnsettled,
        RemovalChildControlFailure::WorktreeRecoveryConflict,
        RemovalChildControlFailure::LimitReached,
    ] {
        assert_eq!(
            removal_child_control_error::<String>(failure),
            RemovalChildControlError::Conflict,
        );
    }
}
