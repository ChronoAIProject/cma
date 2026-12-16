use super::*;
use crate::sandbox::financial_admission::{
    test_support::{restricted, ScriptedStanding},
    SpendingAction,
};

#[tokio::test]
async fn owner_and_trigger_revival_require_standing_before_scheduling() {
    let (service, store) = fixture();
    let owner = caller(
        "owner",
        [Capability::CreateSandbox, Capability::UseOwnSandboxes],
    );
    let paused = admit_paused(&store, "standing", "synthetic-launch-standing").await;
    let refusal = restricted();
    let standing = Arc::new(ScriptedStanding::new([
        Err(refusal.clone()),
        Err(refusal.clone()),
        Ok(()),
    ]));
    service
        .attach_financial_admission(standing.clone())
        .unwrap();

    assert_eq!(
        service.revive(&owner, &paused.id).await,
        Err(SandboxLifecycleCommandError::Financial(refusal.clone()))
    );
    assert_eq!(
        store.get_sandbox(&paused.id).await.unwrap().as_ref(),
        Some(&paused)
    );
    assert_eq!(
        service
            .revive_for_launch(&owner, &paused.id, "synthetic-launch-standing", false)
            .await,
        Err(SandboxServiceError::Financial(refusal))
    );
    assert_eq!(
        store.get_sandbox(&paused.id).await.unwrap().as_ref(),
        Some(&paused)
    );

    let scheduled = service
        .revive_for_launch(&owner, &paused.id, "synthetic-launch-standing", false)
        .await
        .unwrap();
    assert_eq!(
        scheduled.disposition,
        SandboxLaunchCommandDisposition::Scheduled
    );
    assert_eq!(scheduled.sandbox.status, SandboxStatus::Reviving);
    standing.assert_calls(&[
        (owner.subject.clone(), SpendingAction::ResumeSandbox),
        (owner.subject.clone(), SpendingAction::ResumeSandbox),
        (owner.subject.clone(), SpendingAction::ResumeSandbox),
    ]);
}
