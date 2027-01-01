verus! {

pub open spec fn recovery_attachment_route_rule<T, E>(
    observed: Option<Result<T, (RecoveryAttachmentFailure, E)>>,
    result: RecoveryAttachmentAction<T, E>,
) -> bool {
    match result {
        RecoveryAttachmentAction::Attached(attachment) => observed == Some(Ok(attachment)),
        RecoveryAttachmentAction::Retry => observed is None
            || (exists|error: E| observed == Some(Err((RecoveryAttachmentFailure::Unavailable, error)))),
        RecoveryAttachmentAction::Refuse(error) => exists|kind: RecoveryAttachmentFailure|
            kind != RecoveryAttachmentFailure::Unavailable && observed == Some(Err((kind, error))),
    }
}

}
