use cma_core_store::workspace_admission_retry::{exhausted, rules::admission_retry_delay};
use layer2_core::sandbox::store::SandboxStoreError;

#[test]
fn admission_retry_delay_has_the_original_cap() {
    for (attempt, millis) in [
        (0, None),
        (1, Some(1)),
        (2, Some(2)),
        (3, Some(4)),
        (4, Some(8)),
        (5, Some(16)),
        (6, Some(32)),
        (65, Some(32)),
        (usize::MAX, Some(32)),
    ] {
        assert_eq!(admission_retry_delay(attempt), millis);
    }
}

#[test]
fn admission_retry_keeps_the_original_driver_detail() {
    assert_eq!(
        exhausted("workspace admission", None),
        SandboxStoreError::Unavailable(
            "workspace admission exhausted its retry budget: no driver result".into()
        ),
    );
    assert_eq!(
        exhausted("workspace admission", Some(String::new())),
        SandboxStoreError::Unavailable("workspace admission exhausted its retry budget: ".into()),
    );
    assert_eq!(
        exhausted("workspace removal admission", Some("write conflict".into())),
        SandboxStoreError::Unavailable(
            "workspace removal admission exhausted its retry budget: write conflict".into()
        ),
    );
}
use cma_core_store::workspace_admission_retry::rules::{
    claimed_removal_apply, claimed_removal_commit, claimed_removal_open, claimed_removal_outcome,
    claimed_removal_readback, ClaimedOfflineRemoval, ClaimedRemovalApply, ClaimedRemovalCommit,
    ClaimedRemovalFault, ClaimedRemovalOpen, ClaimedRemovalReadbackError,
};
use cma_kit_mongo::transactions::CommitResolution;
use cma_sandbox_domain::status::WorkspaceStatus;

#[test]
fn claimed_removal_routes_each_start_and_apply_result() {
    assert!(matches!(
        claimed_removal_open::<_, &str>(Ok("actual scope")),
        ClaimedRemovalOpen::Opened("actual scope")
    ));
    assert!(matches!(
        claimed_removal_open::<(), _>(Err(("transient start", true))),
        ClaimedRemovalOpen::Retry("transient start")
    ));
    assert!(matches!(
        claimed_removal_open::<(), _>(Err(("permanent start", false))),
        ClaimedRemovalOpen::Unavailable("permanent start")
    ));
    assert!(matches!(
        claimed_removal_apply::<_, &str, &str>(Ok("prepared workspace")),
        ClaimedRemovalApply::Commit("prepared workspace")
    ));
    assert!(matches!(
        claimed_removal_apply::<(), _, &str>(Err(ClaimedRemovalFault::Domain("refused"))),
        ClaimedRemovalApply::AbortDomain("refused")
    ));
    assert!(matches!(
        claimed_removal_apply::<(), (), _>(Err(ClaimedRemovalFault::Retry("explicit retry"))),
        ClaimedRemovalApply::AbortRetry("explicit retry")
    ));
    for transient in [false, true] {
        let action = claimed_removal_apply::<(), (), _>(Err(ClaimedRemovalFault::Driver {
            error: "driver detail",
            transient,
        }));
        assert!(if transient {
            matches!(action, ClaimedRemovalApply::AbortRetry("driver detail"))
        } else {
            matches!(action, ClaimedRemovalApply::AbortUnavailable("driver detail"))
        });
    }
}

#[test]
fn claimed_removal_requires_exact_readback_after_unknown_commit() {
    assert!(matches!(
        claimed_removal_commit::<&str>(CommitResolution::Committed),
        ClaimedRemovalCommit::Return
    ));
    assert!(matches!(
        claimed_removal_commit(CommitResolution::Retry("aborted")),
        ClaimedRemovalCommit::Retry("aborted")
    ));
    assert!(matches!(
        claimed_removal_commit(CommitResolution::Unknown("uncertain")),
        ClaimedRemovalCommit::Reconcile("uncertain")
    ));
    assert!(matches!(
        claimed_removal_commit(CommitResolution::Failed("commit failure")),
        ClaimedRemovalCommit::Unavailable("commit failure")
    ));
    assert!(matches!(
        claimed_removal_readback::<_, _, &str>("prepared workspace", "uncertain", Ok(true)),
        Ok("prepared workspace")
    ));
    assert!(matches!(
        claimed_removal_readback::<_, _, &str>("prepared workspace", "uncertain", Ok(false)),
        Err(ClaimedRemovalReadbackError::Unknown("uncertain"))
    ));
    assert!(matches!(
        claimed_removal_readback("prepared workspace", "uncertain", Err("read error")),
        Err(ClaimedRemovalReadbackError::Read("read error"))
    ));
}

#[test]
fn claimed_removal_only_completes_on_removed() {
    for (status, expected) in [(WorkspaceStatus::Removed, true), (WorkspaceStatus::Removing, false)] {
        assert_eq!(
            claimed_removal_outcome::<&str>(ClaimedOfflineRemoval::Observed(status)),
            Ok(expected)
        );
    }
    assert_eq!(
        claimed_removal_outcome::<&str>(ClaimedOfflineRemoval::ParentNotReady),
        Ok(false)
    );
    assert_eq!(
        claimed_removal_outcome(ClaimedOfflineRemoval::Failed("original refusal")),
        Err("original refusal")
    );
}
