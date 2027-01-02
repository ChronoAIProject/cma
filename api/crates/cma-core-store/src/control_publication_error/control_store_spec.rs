verus! {

pub open spec fn publication_control_error_result<C, S, D>(
    error: Publication<StorageFailure<PublicationStoreError<C, S>, D>>,
    result: PublicationControlError<C, S, D>,
) -> bool {
    match result {
        PublicationControlError::TurnUnsettled =>
            error is LegacyTurnUnsettled || error matches Publication::Log(StorageFailure::Capacity),
        PublicationControlError::Conflict => error is LegacyConflict,
        PublicationControlError::Missing =>
            error matches Publication::Log(StorageFailure::Domain(PublicationStoreError::Missing)),
        PublicationControlError::Corrupt(detail) =>
            error matches Publication::Log(StorageFailure::Domain(PublicationStoreError::Corrupt(original)))
                && detail == original,
        PublicationControlError::Unavailable(observed) =>
            error matches Publication::Log(StorageFailure::Domain(PublicationStoreError::Other(original)))
                && observed == original,
        PublicationControlError::Driver(observed) =>
            error matches Publication::Log(StorageFailure::Driver(original)) && observed == original,
    }
}

}
