verus! {

pub open spec fn publication_write_failure_rule(
    duplicate_key: bool, row: PublicationRow, failure: PublicationWriteFailure,
) -> bool {
    &&& (failure is Driver) == !duplicate_key
    &&& (failure is Duplicate) == (duplicate_key && row is Aggregate)
    &&& (failure is SequenceConflict) == (duplicate_key && row is Log)
}

} // verus!
