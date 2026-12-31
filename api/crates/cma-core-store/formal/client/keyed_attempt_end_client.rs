use cma_core_store::agent_log_segments::keyed::append::rules::*;
use cma_kit_mongo::transactions::CommitResolution;
use vstd::prelude::*;

verus! {

const KNOWN: DriverFault = DriverFault { unknown: false, transient: false };
const TRANSIENT: DriverFault = DriverFault { unknown: false, transient: true };
const UNKNOWN: DriverFault = DriverFault { unknown: true, transient: true };

pub fn an_unknown_start_keeps_the_claim() {
    let again = start_end(TRANSIENT, Some(3u8));
    let refused = start_end(KNOWN, Some(3u8));
    let kept = start_end::<u8>(KNOWN, None);
    let unknown = start_end(UNKNOWN, Some(3u8));
    assert(again is Again && refused == StartEnd::Refuse(3u8) && kept is Keep && unknown is Keep); // checks keyed_start_end_rule with keyed_attempt_end_client::an_unknown_start_keeps_the_claim in agent_log_keyed_publication::a_failed_start_releases_only_a_known_abort
}

pub fn an_unknown_step_keeps_the_claim() {
    let changed = step_end(Step::Publish, StepFault::Conflict);
    let suggestion = step_end(Step::Enqueue, StepFault::Conflict);
    let refused = step_end(Step::Publish, StepFault::Refused);
    let again = step_end(Step::Enqueue, StepFault::Driver(TRANSIENT));
    let failed = step_end(Step::Publish, StepFault::Driver(KNOWN));
    let unknown = step_end(Step::Publish, StepFault::Driver(UNKNOWN));
    assert(changed is Again && suggestion is Refuse && refused is Refuse && again is Again && failed is Refuse && unknown is Keep); // checks keyed_step_end_rule with keyed_attempt_end_client::an_unknown_step_keeps_the_claim in agent_log_keyed_publication::a_failed_publication_keeps_only_an_unknown_result
}

pub fn only_a_known_abort_releases_a_commit() {
    let stored = commit_end::<u8, u8>(Sent::Answered(CommitResolution::Committed));
    let again = commit_end::<u8, u8>(Sent::Answered(CommitResolution::Retry(1)));
    let unknown = commit_end::<u8, u8>(Sent::Answered(CommitResolution::Unknown(2)));
    let failed = commit_end::<u8, u8>(Sent::Answered(CommitResolution::Failed(3)));
    let aborted = commit_end::<u8, u8>(Sent::Aborted(4));
    let silent = commit_end::<u8, u8>(Sent::Unacknowledged(5));
    assert(stored is Stored && again is Again && unknown is ReadBack && failed == CommitEnd::<u8, u8>::Keep(3) && aborted == CommitEnd::<u8, u8>::Refuse(4) && silent == CommitEnd::<u8, u8>::Keep(5)); // checks keyed_commit_end_rule with keyed_attempt_end_client::only_a_known_abort_releases_a_commit in agent_log_keyed_publication::a_commit_releases_only_a_known_abort
}

}
