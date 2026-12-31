use cma_core_store::agent_log_segments::writer_transactions::rules::*;
use cma_kit_mongo::transactions::CommitResolution;
use vstd::prelude::*;

verus! {

pub fn a_commit_without_a_reply_stays_unknown() {
    let stored = commit_result::<u8>(CommitResolution::Committed);
    let unknown = commit_result(CommitResolution::Unknown(1u8));
    let conflict = commit_result(CommitResolution::Retry(2u8));
    let failed = commit_result(CommitResolution::Failed(3u8));
    assert(stored is Stored && unknown is Unknown && conflict is Conflict && failed == CommitResult::Failed(3u8)); // checks writer_commit_result_rule with writer_transactions_client::a_commit_without_a_reply_stays_unknown in agent_log_writer_commit::a_commit_without_a_reply_stays_unknown
}

}
