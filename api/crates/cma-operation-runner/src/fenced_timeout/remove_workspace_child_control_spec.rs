verus! {

pub open spec fn removal_child_control_error_result<E>(
    failure: RemovalChildControlFailure<E>,
    result: RemovalChildControlError<E>,
) -> bool {
    match failure {
        RemovalChildControlFailure::Corrupt(detail) => result == RemovalChildControlError::Corrupt(detail),
        RemovalChildControlFailure::Unavailable(detail) => result == RemovalChildControlError::Unavailable(detail),
        RemovalChildControlFailure::CreditRestricted
        | RemovalChildControlFailure::NotFound
        | RemovalChildControlFailure::StatusConflict
        | RemovalChildControlFailure::WorkConflict
        | RemovalChildControlFailure::StopReasonConflict
        | RemovalChildControlFailure::Conflict
        | RemovalChildControlFailure::RestartEvidenceRequired
        | RemovalChildControlFailure::RestartTurnUnsettled
        | RemovalChildControlFailure::WorktreeRecoveryConflict
        | RemovalChildControlFailure::LimitReached => result is Conflict,
    }
}

}
