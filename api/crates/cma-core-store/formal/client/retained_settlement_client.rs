use cma_core_store::retained_provider_readback::settlement_rules::{
    settled_commit, staged_write, SettledCommit, StagedWrite,
};
use cma_kit_mongo::transactions::CommitResolution;
use cma_operation_runner::fenced_timeout::Confirmed;
use vstd::prelude::*;

verus! {
    pub fn only_an_applied_write_commits(value: u64, error: u8) {
        let applied = staged_write(Ok::<Confirmed<u64>, u8>(Confirmed::Applied(value)));
        let replayed = staged_write(Ok::<Confirmed<u64>, u8>(Confirmed::Replayed(value)));
        let fenced = staged_write(Ok::<Confirmed<u64>, u8>(Confirmed::StaleFence));
        let superseded = staged_write(Ok::<Confirmed<u64>, u8>(Confirmed::Superseded));
        let refused = staged_write(Err::<Confirmed<u64>, u8>(error));
        let ghost exact = applied == StagedWrite::<u64, u8>::Commit(value)
            && replayed == StagedWrite::<u64, u8>::Abort(Ok(Confirmed::Replayed(value)))
            && fenced == StagedWrite::<u64, u8>::Abort(Ok(Confirmed::StaleFence))
            && superseded == StagedWrite::<u64, u8>::Abort(Ok(Confirmed::Superseded))
            && refused == StagedWrite::<u64, u8>::Abort(Err(error));
        assert(exact); // checks staged_write_rule with retained_settlement_client::only_an_applied_write_commits in retained_transition_permit::only_an_applied_write_is_committed
    }

    pub fn only_an_unknown_commit_is_read_back(error: u8) {
        let committed = settled_commit(CommitResolution::<u8>::Committed);
        let unknown = settled_commit(CommitResolution::Unknown(error));
        let retry = settled_commit(CommitResolution::Retry(error));
        let failed = settled_commit(CommitResolution::Failed(error));
        let ghost exact = committed is Applied && unknown == SettledCommit::ReadBack(error)
            && retry == SettledCommit::Unavailable(error) && failed == SettledCommit::Unavailable(error);
        assert(exact); // checks settled_commit_rule with retained_settlement_client::only_an_unknown_commit_is_read_back in retained_transition_permit::only_an_unknown_commit_is_read_back
    }
}
