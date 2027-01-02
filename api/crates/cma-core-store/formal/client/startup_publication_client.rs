use cma_core_store::agent_worker_transaction::{
    startup_publication::rules::*,
    startup_ready::rules::ReadyAnswer,
};
use vstd::prelude::*;

verus! {

fn a_publication_needs_its_open_and_a_time() {
    let both = ready_asked(true, Some(7));
    let open = ready_asked(false, Some(7));
    let time = ready_asked(true, None);
    assert(both && !open && !time); // checks ready_asked_rule with startup_publication_client::a_publication_needs_its_open_and_a_time in startup_publication::a_publication_needs_its_open_and_a_time
}

fn only_a_released_lease_is_committed() {
    let ended = publication_committed(Some(ReadyAnswer::Committed));
    let refused = publication_committed(None);
    let lost = publication_committed(Some(ReadyAnswer::Superseded));
    let replayed = publication_committed(Some(ReadyAnswer::Replayed));
    let stale = publication_committed(Some(ReadyAnswer::StaleFence));
    let unresolved = publication_committed(Some(ReadyAnswer::Unresolved));
    assert(ended && !refused && !lost && !replayed && !stale && !unresolved); // checks ready_commit_rule with startup_publication_client::only_a_released_lease_is_committed in startup_publication::only_a_released_lease_is_committed
}

fn an_unreadable_receipt_leaves_a_start_unresolved() {
    let read = reread_answer::<u8, u16>(Ok(1), 2);
    let damaged = reread_answer::<u8, u16>(Err(7), 2);
    assert(read == 1 && damaged == 2); // checks ready_reread_rule with startup_publication_client::an_unreadable_receipt_leaves_a_start_unresolved in startup_publication::an_unreadable_receipt_leaves_a_start_unresolved
}

fn only_an_unknown_commit_is_read_back() {
    let settled = publication_end::<u8, bool>(PublicationRun::Settled(7));
    let unknown = publication_end::<u8, bool>(PublicationRun::Unknown(7, true));
    let exhausted = publication_end::<u8, bool>(PublicationRun::Exhausted(true));
    let deadline = publication_end::<u8, bool>(PublicationRun::Deadline);
    assert(settled == PublicationEnd::<u8, bool>::Answer(7) && unknown == PublicationEnd::<u8, bool>::Reread(true) && exhausted == PublicationEnd::<u8, bool>::Exhausted(true) && deadline is Deadline); // checks publication_end_rule with startup_publication_client::only_an_unknown_commit_is_read_back in startup_publication::only_an_unknown_commit_is_read_back
}

}
