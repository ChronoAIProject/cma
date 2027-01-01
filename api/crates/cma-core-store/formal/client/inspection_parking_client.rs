use cma_core_store::agent_inspection_park::parking::rules::*;
use cma_kit_mongo::transactions::CommitResolution;
use cma_sandbox_domain::ownership::OwnershipError;
use vstd::prelude::*;

verus! {

type Answer = Result<Option<Option<ParkedCommit<u8, u64>>>, u32>;
type Parked = Result<Option<u8>, OwnershipError>;

fn converted(error: u64) -> (refusal: u32)
    ensures refusal == error % 1000 + 1000,
{
    (error % 1000) as u32 + 1000
}

fn still_unknown() -> (error: OwnershipError)
    ensures error is IncompatibleProtocol,
{
    OwnershipError::IncompatibleProtocol
}

fn only_enabled_parking_of_owned_agents_parks() {
    let both = parking_owned(true, true);
    let disabled = parking_owned(false, true);
    let unowned = parking_owned(true, false);
    assert(both && !disabled && !unowned); // checks inspection_parking_rule with inspection_parking_client::only_enabled_parking_of_owned_agents_parks in inspection_parking::every_end_of_a_park_has_its_answer
}

fn every_commit_of_a_park_has_its_answer() {
    let stored: Answer = park_committed(5, CommitResolution::Committed, converted);
    let again: Answer = park_committed(5, CommitResolution::Retry(1), converted);
    let unknown: Answer = park_committed(5, CommitResolution::Unknown(2), converted);
    let failed: Answer = park_committed(5, CommitResolution::Failed(3), converted);
    assert(stored == Answer::Ok(Some(Some(ParkedCommit::Stored(5)))) && again == Answer::Ok(None) && unknown == Answer::Ok(Some(Some(ParkedCommit::Unknown { id: 5, error: 2 }))) && failed == Answer::Err(1003)); // checks inspection_park_commit_rule with inspection_parking_client::every_commit_of_a_park_has_its_answer in inspection_parking::every_end_of_a_park_has_its_answer
}

fn an_unknown_park_needs_its_row_and_its_owner() {
    let stored: Parked = unknown_park(Ok(()), true, 5, still_unknown);
    let missing: Parked = unknown_park(Ok(()), false, 5, still_unknown);
    let replaced: Parked = unknown_park(Err(OwnershipError::Stale), true, 5, still_unknown);
    let unread: Parked = unknown_park(Err(OwnershipError::IncompatibleProtocol), true, 5, still_unknown);
    assert(stored == Parked::Ok(Some(5)) && missing is Err && replaced == Parked::Ok(None) && unread is Err); // checks inspection_park_unknown_rule with inspection_parking_client::an_unknown_park_needs_its_row_and_its_owner in inspection_parking::every_end_of_a_park_has_its_answer
}

proof fn a_committed_park_has_one_answer<I, E, X, F: FnOnce(E) -> X>(
    id: I, resolution: CommitResolution<E>, failed: F, one: Result<Option<Option<ParkedCommit<I, E>>>, X>, other: Result<Option<Option<ParkedCommit<I, E>>>, X>,
)
    requires
        resolution matches CommitResolution::Failed(error) ==> cma_core_store::rules::answers_one_result_to(failed, error),
        inspection_park_commit_rule(id, resolution, failed, one),
        inspection_park_commit_rule(id, resolution, failed, other),
    ensures one == other,
{
}

proof fn an_unknown_park_has_one_answer<I, F: FnOnce() -> OwnershipError>(
    owned: Result<(), OwnershipError>, recorded: bool, id: I, unknown: F, one: Result<Option<I>, OwnershipError>, other: Result<Option<I>, OwnershipError>,
)
    requires
        owned is Ok && !recorded ==> cma_core_store::rules::answers_one_result(unknown),
        inspection_park_unknown_rule(owned, recorded, id, unknown, one),
        inspection_park_unknown_rule(owned, recorded, id, unknown, other),
    ensures one == other,
{
}

} // verus!
