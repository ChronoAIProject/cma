verus! {

pub open spec fn checkpoint_read_rule(receipt: &str, result: CheckpointRead<'_>) -> bool {
    &&& (result.receipt.0@, result.receipt.1@) == ("_id"@, receipt@)
    &&& result.revision_field@ == "receipt_revision"@
    &&& result.payload_field@ == "checkpoint"@
}

pub open spec fn checkpoint_resume_rule(
    saved: Option<(Option<i64>, Option<&str>)>, claimed: u64, result: CheckpointResume<'_>,
) -> bool {
    match saved {
        None => result is Empty,
        Some((revision, payload)) => match result {
            CheckpointResume::Empty => false,
            CheckpointResume::Decode(encoded) =>
                revision.is_some() && 0 <= (revision->Some_0 as int) && (revision->Some_0 as int) < (claimed as int) &&
                payload.is_some() && encoded@ == payload->Some_0@,
            CheckpointResume::Unavailable =>
                revision.is_none() || revision->Some_0 < 0 || (claimed as int) <= (revision->Some_0 as int) ||
                payload.is_none(),
        },
    }
}

}
