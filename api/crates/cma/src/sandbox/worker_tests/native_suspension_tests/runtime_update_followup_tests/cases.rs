use super::*;

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn image_update_failed_boot_and_rollback_preserve_financial_hold() {
    run_paused_followup_with_hold(
        Some(BootFault::StartupRejected),
        StandingDuringUpdate::RestrictDuringRollback,
    )
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn image_update_rollback_preserves_newer_financial_standing() {
    run_paused_followup_with_hold(
        Some(BootFault::StartupRejected),
        StandingDuringUpdate::RenewBeforeImageAdmission,
    )
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn image_boot_with_changed_pod_keeps_hold_and_allows_one_current_launch() {
    run_paused_followup_with_hold(
        Some(BootFault::PodAuthorityLost),
        StandingDuringUpdate::Stable,
    )
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn image_boot_with_changed_pod_preserves_default_off_rollback() {
    run_paused_followup_with_hold(
        Some(BootFault::PodAuthorityLostOff),
        StandingDuringUpdate::Absent,
    )
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn image_assignment_refusal_rolls_back_without_a_financial_hold() {
    run_paused_followup_with_hold(
        Some(BootFault::AssignmentRejected),
        StandingDuringUpdate::Absent,
    )
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn a_persisted_restriction_blocks_the_pending_image_followup() {
    run_paused_followup_with_hold(None, StandingDuringUpdate::RestrictBeforeImageAdmission).await;
}
