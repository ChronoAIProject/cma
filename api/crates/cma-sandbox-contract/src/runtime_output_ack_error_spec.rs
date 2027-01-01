verus! {

pub open spec fn ack_error_disposition_rule(
    error: AdmittedAckError,
    result: AckErrorDisposition,
) -> bool {
    match error {
        AdmittedAckError::IdentityTooLarge =>
            result == AckErrorDisposition::Rejected("runtime acknowledgement identity exceeds its bound"),
        AdmittedAckError::Poisoned =>
            result == AckErrorDisposition::Unavailable("runtime acknowledgement queue is poisoned"),
        AdmittedAckError::Full =>
            result == AckErrorDisposition::AtCapacity("runtime acknowledgement queue is full"),
        AdmittedAckError::Closed =>
            result == AckErrorDisposition::Unavailable("runtime acknowledgement link ended"),
        AdmittedAckError::InvalidCapacity =>
            result == AckErrorDisposition::Rejected("acknowledgement capacity must be positive"),
        AdmittedAckError::OwnershipRequired =>
            result == AckErrorDisposition::Unsupported("runtime acknowledgement has no admitted queue"),
        AdmittedAckError::Admission(refusal) =>
            result == AckErrorDisposition::Admission(refusal),
    }
}

}
