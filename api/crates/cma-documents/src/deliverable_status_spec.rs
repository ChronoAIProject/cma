verus! {

pub open spec fn deliverable_read_status_result(
    observed: Result<DeliverableStatus, ObservedDeliverableFailure>,
    result: DeliverableStatus,
) -> bool {
    use DeliverableStatus::*;
    use ObservedDeliverableFailure::*;
    observed == Ok(result)
        || match result {
            Changed => observed == Err(ContentChanged),
            Missing => observed == Err(FileMissing),
            TooLarge => observed == Err(FileTooLarge),
            NotReady => observed == Err(FileNotReady),
            Denied => observed == Err(ArtifactAccessRefused) || observed == Err(FileAccessRefused)
                || observed == Err(DocumentMissing),
            Unavailable => observed == Err(Other),
            Ready | Unchecked | VersionChanged => false,
        }
}

pub open spec fn deliverable_revision_status_result(
    current: u64,
    requested: u64,
    result: DeliverableStatus,
) -> bool {
    (result is Ready && current == requested) || (result is VersionChanged && current != requested)
}

pub open spec fn may_confirm_deliverable_result(status: DeliverableStatus, result: bool) -> bool {
    result <==> status is Ready || status is VersionChanged
}

}
