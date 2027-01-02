use cma_core_store::retained_provider_readback::settlement_rules::{
    retained_permit_commit_matches, retained_readback_replay, settled_commit, staged_write,
    SettledCommit, StagedWrite,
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
        assert(exact); // checks staged_write_rule with retained_settlement_client::only_an_applied_write_commits in retained_revive_readback::only_an_applied_write_is_committed
    }

    pub fn terminal_commit_requires_applied_and_publication_data(value: u64, error: u8) {
        use cma_core_store::retained_provider_readback::settlement_rules::{staged_terminal, StagedTerminal};

        let applied = staged_terminal(Ok::<_, u8>(Confirmed::Applied(())), Some(value));
        let missing = staged_terminal(Ok::<_, u8>(Confirmed::Applied(())), None::<u64>);
        let replayed = staged_terminal(Ok::<_, u8>(Confirmed::Replayed(())), Some(value));
        let refused = staged_terminal(Err(error), Some(value));
        let fenced = staged_terminal(Ok::<_, u8>(Confirmed::StaleFence), Some(value));
        let superseded = staged_terminal(Ok::<_, u8>(Confirmed::Superseded), Some(value));
        let ghost exact = applied == StagedTerminal::<u64, u8>::Commit(value)
            && missing == StagedTerminal::<u64, u8>::Abort(Ok(Confirmed::Applied(())))
            && replayed == StagedTerminal::<u64, u8>::Abort(Ok(Confirmed::Replayed(())))
            && refused == StagedTerminal::<u64, u8>::Abort(Err(error))
            && fenced == StagedTerminal::<u64, u8>::Abort(Ok(Confirmed::StaleFence))
            && superseded == StagedTerminal::<u64, u8>::Abort(Ok(Confirmed::Superseded));
        assert(exact); // checks staged_terminal_rule with retained_settlement_client::terminal_commit_requires_applied_and_publication_data in retained_revive_readback::terminal_commit_requires_its_actual_publication_data
    }

    pub fn only_an_unknown_commit_is_read_back(error: u8) {
        let committed = settled_commit(CommitResolution::<u8>::Committed);
        let unknown = settled_commit(CommitResolution::Unknown(error));
        let retry = settled_commit(CommitResolution::Retry(error));
        let failed = settled_commit(CommitResolution::Failed(error));
        let ghost exact = committed is Applied && unknown == SettledCommit::ReadBack(error)
            && retry == SettledCommit::Unavailable(error) && failed == SettledCommit::Unavailable(error);
        assert(exact); // checks settled_commit_rule with retained_settlement_client::only_an_unknown_commit_is_read_back in retained_revive_readback::only_an_unknown_commit_is_read_back
    }

    pub fn permit_readback_needs_every_required_value() {
        let query_only = retained_permit_commit_matches(None);
        let pair = retained_permit_commit_matches(Some((true, Some(true))));
        let permit_only = retained_permit_commit_matches(Some((true, None)));
        let wrong_stop = retained_permit_commit_matches(Some((true, Some(false))));
        let wrong_permit = retained_permit_commit_matches(Some((false, Some(true))));
        let wrong_permit_only = retained_permit_commit_matches(Some((false, None)));
        let wrong_pair = retained_permit_commit_matches(Some((false, Some(false))));
        assert(query_only && pair && permit_only && !wrong_stop && !wrong_permit && !wrong_permit_only && !wrong_pair); // checks retained_permit_commit_rule with retained_settlement_client::permit_readback_needs_every_required_value in retained_revive_readback::a_readback_replays_only_the_original_confirmed_value
    }

    pub fn replay_retains_the_original_result_and_refusal(value: u64, error: u8) {
        let dispatch = retained_readback_replay(None, value, error);
        let permit = retained_readback_replay(Some((true, None)), value, error);
        let pair = retained_readback_replay(Some((true, Some(true))), value, error);
        let wrong_permit = retained_readback_replay(Some((false, Some(true))), value, error);
        let wrong_stop = retained_readback_replay(Some((true, Some(false))), value, error);
        let ghost exact = dispatch == Ok(Confirmed::Replayed(value))
            && permit == Ok(Confirmed::Replayed(value)) && pair == Ok(Confirmed::Replayed(value))
            && wrong_permit == Err(error) && wrong_stop == Err(error);
        assert(exact); // checks retained_readback_replay_rule with retained_settlement_client::replay_retains_the_original_result_and_refusal in retained_revive_readback::a_readback_replays_only_the_original_confirmed_value
    }

    pub fn terminal_commit_binds_each_witness(
        expected: Option<cma_core_store::retained_provider_readback::settlement_rules::ReviveTerminalBinding<'_>>,
        stored: cma_core_store::retained_provider_readback::settlement_rules::ReviveTerminalWitness<'_>,
    ) {
        use cma_core_store::retained_provider_readback::settlement_rules::{
            revive_terminal_commit_matches, ReviveTerminalBinding, ReviveTerminalWitness,
        };

        let confirmed = revive_terminal_commit_matches(expected, stored);
        let request = ReviveTerminalBinding {
            sandbox: "sandbox-a", operation: "revive-a", kind: "revive_sandbox",
            lease_fence: 7, receipt_fence: 7, fingerprint: "original",
            status: "active", phase: "executing",
        };
        let exact = ReviveTerminalWitness {
            sandbox: Some("sandbox-a"), operation: Some("revive-a"), kind: Some("revive_sandbox"),
            lease_fence: Some(7), receipt_fence: Some(7), fingerprint: Some("original"),
            receipt_fields: 2, status: Some("active"), record_status: Some("active"),
            committed_phase: Some("executing"), lease_phase: Some("executing"),
        };
        let mismatched = ReviveTerminalWitness { record_status: Some("retiring"), ..exact };
        let accepted = revive_terminal_commit_matches(Some(request), exact);
        let wrong_mirror = revive_terminal_commit_matches(Some(request), mismatched);
        proof {
            reveal_strlit("active");
            reveal_strlit("retiring");
        }
        let ghost valid = expected matches Some(write)
            && stored.receipt_fields == 2
            && stored.lease_fence == Some(write.lease_fence)
            && stored.receipt_fence == Some(write.receipt_fence)
            && (stored.sandbox matches Some(id) && id@ == write.sandbox@)
            && (stored.operation matches Some(id) && id@ == write.operation@)
            && (stored.kind matches Some(kind) && kind@ == write.kind@)
            && (stored.fingerprint matches Some(fingerprint) && fingerprint@ == write.fingerprint@)
            && (stored.status matches Some(status) && status@ == write.status@)
            && (stored.record_status matches Some(status) && status@ == write.status@)
            && (stored.committed_phase matches Some(phase) && phase@ == write.phase@)
            && (stored.lease_phase matches Some(phase) && phase@ == write.phase@);
        assert(confirmed == valid && accepted && !wrong_mirror); // checks revive_terminal_commit_rule with retained_settlement_client::terminal_commit_binds_each_witness in retained_revive_readback::a_revive_terminal_row_requires_its_exact_lease_and_receipt
    }
}
