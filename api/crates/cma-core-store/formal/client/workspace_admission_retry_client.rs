use cma_core_store::workspace_admission_retry::rules::*;
use cma_kit_mongo::transactions::CommitResolution;
use cma_sandbox_domain::status::WorkspaceStatus;
use vstd::prelude::*;

verus! {
    pub fn retry_starts_after_attempt_zero_and_caps_at_32() {
        let first = admission_retry_delay(0);
        let second = admission_retry_delay(1);
        let before_cap = admission_retry_delay(5);
        let cap = admission_retry_delay(6);
        let ceiling = admission_retry_delay(usize::MAX);
        assert(first is None && second == Some(1u64) && before_cap == Some(16u64) && cap == Some(32u64) && ceiling == Some(32u64)); // checks admission_retry_delay_rule as workspace-admission-retry-delay with workspace_admission_retry_client::retry_starts_after_attempt_zero_and_caps_at_32 in workspace_admission_retry::admission_retry_delay_has_the_original_cap
    }

    pub fn retry_detail_distinguishes_empty_and_absent() {
        let empty = admission_retry_detail(Some(""));
        let absent = admission_retry_detail(None);
        assert(empty@ == ""@ && absent@ == "no driver result"@); // checks admission_retry_detail_rule as workspace-admission-retry-detail with workspace_admission_retry_client::retry_detail_distinguishes_empty_and_absent in workspace_admission_retry::admission_retry_keeps_the_original_driver_detail
    }

    pub fn claimed_removal_start_retains_the_scope_and_original_errors() {
        let opened = claimed_removal_open::<u64, u64>(Ok(10));
        let retry = claimed_removal_open::<u64, u64>(Err((20, true)));
        let unavailable = claimed_removal_open::<u64, u64>(Err((30, false)));
        let ghost expected = (opened matches ClaimedRemovalOpen::Opened(scope) && scope == 10)
            && (retry matches ClaimedRemovalOpen::Retry(error) && error == 20)
            && (unavailable matches ClaimedRemovalOpen::Unavailable(error) && error == 30);
        assert(expected); // checks claimed_removal_open_result as claimed_removal_open_result with workspace_admission_retry_client::claimed_removal_start_retains_the_scope_and_original_errors in workspace_admission_retry::claimed_removal_routes_each_start_and_apply_result
    }

    pub fn claimed_removal_apply_only_commits_success() {
        let apply = claimed_removal_apply::<u64, u64, u64>(Ok(10));
        let domain = claimed_removal_apply::<u64, u64, u64>(Err(ClaimedRemovalFault::Domain(20)));
        let retry = claimed_removal_apply::<u64, u64, u64>(Err(ClaimedRemovalFault::Retry(30)));
        let transient = claimed_removal_apply::<u64, u64, u64>(Err(ClaimedRemovalFault::Driver { error: 40, transient: true }));
        let unavailable = claimed_removal_apply::<u64, u64, u64>(Err(ClaimedRemovalFault::Driver { error: 50, transient: false }));
        let ghost expected = (apply matches ClaimedRemovalApply::Commit(workspace) && workspace == 10)
            && (domain matches ClaimedRemovalApply::AbortDomain(error) && error == 20)
            && (retry matches ClaimedRemovalApply::AbortRetry(error) && error == 30)
            && (transient matches ClaimedRemovalApply::AbortRetry(error) && error == 40)
            && (unavailable matches ClaimedRemovalApply::AbortUnavailable(error) && error == 50);
        assert(expected); // checks claimed_removal_apply_result as claimed_removal_apply_result with workspace_admission_retry_client::claimed_removal_apply_only_commits_success in workspace_admission_retry::claimed_removal_routes_each_start_and_apply_result
    }

    pub fn claimed_removal_unknown_commit_never_replays_the_mutation() {
        let confirmed = claimed_removal_commit::<u64>(CommitResolution::Committed);
        let retry = claimed_removal_commit(CommitResolution::Retry(10u64));
        let unknown = claimed_removal_commit(CommitResolution::Unknown(20u64));
        let failure = claimed_removal_commit(CommitResolution::Failed(30u64));
        let ghost expected = confirmed is Return && (retry matches ClaimedRemovalCommit::Retry(error) && error == 10)
            && (unknown matches ClaimedRemovalCommit::Reconcile(error) && error == 20)
            && (failure matches ClaimedRemovalCommit::Unavailable(error) && error == 30);
        assert(expected); // checks claimed_removal_commit_result as claimed_removal_commit_result with workspace_admission_retry_client::claimed_removal_unknown_commit_never_replays_the_mutation in workspace_admission_retry::claimed_removal_requires_exact_readback_after_unknown_commit
    }

    pub fn claimed_removal_readback_keeps_the_exact_result_or_error() {
        let confirmed = claimed_removal_readback::<u64, u64, u64>(10, 20, Ok(true));
        let absent = claimed_removal_readback::<u64, u64, u64>(10, 20, Ok(false));
        let failure = claimed_removal_readback(10u64, 20u64, Err(30u64));
        let ghost expected = confirmed == Ok(10)
            && (absent matches Err(ClaimedRemovalReadbackError::Unknown(error)) && error == 20)
            && (failure matches Err(ClaimedRemovalReadbackError::Read(error)) && error == 30);
        assert(expected); // checks claimed_removal_readback_result as claimed_removal_readback_result with workspace_admission_retry_client::claimed_removal_readback_keeps_the_exact_result_or_error in workspace_admission_retry::claimed_removal_requires_exact_readback_after_unknown_commit
    }

    pub fn claimed_offline_removal_distinguishes_pending_and_failed() {
        let removed = claimed_removal_outcome::<u64>(ClaimedOfflineRemoval::Observed(WorkspaceStatus::Removed));
        let pending = claimed_removal_outcome::<u64>(ClaimedOfflineRemoval::Observed(WorkspaceStatus::Removing));
        let stopped = claimed_removal_outcome::<u64>(ClaimedOfflineRemoval::ParentNotReady);
        let failure = claimed_removal_outcome(ClaimedOfflineRemoval::Failed(40u64));
        assert(removed == Ok(true) && pending == Ok(false) && stopped == Ok(false) && failure == Err(40)); // checks claimed_removal_outcome_result as claimed_removal_outcome_result with workspace_admission_retry_client::claimed_offline_removal_distinguishes_pending_and_failed in workspace_admission_retry::claimed_removal_only_completes_on_removed
    }
}
