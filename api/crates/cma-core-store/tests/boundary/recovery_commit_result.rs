use cma_core_store::agent_capacity_recovery::commit_result::{
    recovery_commit_result, RecoveryCommit,
};
use cma_kit_mongo::transactions::CommitResolution;

#[test]
fn recovery_commit_retains_work_only_on_confirmation() {
    let proposed = String::from("prepared outcome");
    assert_eq!(
        recovery_commit_result(CommitResolution::<u8>::Committed, proposed.clone()),
        RecoveryCommit::Recorded(proposed.clone())
    );
    assert_eq!(
        recovery_commit_result(CommitResolution::Retry(1_u8), proposed.clone()),
        RecoveryCommit::KnownAbort
    );
    assert_eq!(
        recovery_commit_result(CommitResolution::Unknown(2_u8), proposed.clone()),
        RecoveryCommit::Unknown
    );
    assert_eq!(
        recovery_commit_result(CommitResolution::Failed(3_u8), proposed),
        RecoveryCommit::Unknown
    );
}
