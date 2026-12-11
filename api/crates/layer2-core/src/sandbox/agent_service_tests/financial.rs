use super::*;
use crate::sandbox::financial_admission::{
    test_support::{restricted, ScriptedStanding},
    FinancialAdmissionError, SpendingAction,
};
use crate::sandbox::store::AgentStore;

#[tokio::test]
async fn trigger_agent_replays_committed_creation_during_financial_refusals() {
    let (service, store, profiles, reference) = setup(
        SandboxStatus::Active,
        WorkspaceStatus::Ready,
        3,
        "owner",
        ProfileVisibility::Private,
    )
    .await;
    let owner = launch_caller("owner", Capability::CreateSandbox);
    let workspace = workspace(WorkspaceStatus::Ready).id;
    let request_for = |launch_id: &str| {
        let mut creation = request(
            reference.clone(),
            AgentOrigin::Trigger {
                trigger_id: "synthetic-trigger".into(),
                launch_id: launch_id.into(),
            },
        );
        creation.first_message = None;
        creation
    };
    let original = request_for("synthetic-launch-original");
    let failures = [restricted(), FinancialAdmissionError::Unavailable];
    let standing = Arc::new(ScriptedStanding::new(
        std::iter::once(Ok(())).chain(failures.iter().cloned().map(Err)),
    ));
    service
        .attach_financial_admission(standing.clone())
        .unwrap();

    let first = service
        .create_for_launch(
            &owner,
            Capability::CreateSandbox,
            &workspace,
            original.clone(),
        )
        .await
        .unwrap();
    let mut changed = original.clone();
    changed.title = Some("Different synthetic work".into());
    assert_eq!(
        service
            .create_for_launch(&owner, Capability::CreateSandbox, &workspace, changed)
            .await,
        Err(AgentServiceError::CreationConflict)
    );
    for (attempt, failure) in failures.into_iter().enumerate() {
        let new_request = request_for(&format!("synthetic-launch-{attempt}"));
        assert_eq!(
            service
                .create_for_launch(&owner, Capability::CreateSandbox, &workspace, new_request)
                .await,
            Err(AgentServiceError::Financial(failure))
        );
        let replay = service
            .create_for_launch(
                &owner,
                Capability::CreateSandbox,
                &workspace,
                original.clone(),
            )
            .await
            .unwrap();
        assert_eq!(replay, first);
    }
    assert_eq!(uses(&profiles, &reference.id).await, 1);
    assert_eq!(
        store
            .list_agents(&owner.subject, &Default::default())
            .await
            .unwrap()
            .items,
        vec![first]
    );
    standing.assert_calls(&vec![(owner.subject, SpendingAction::NewConversation); 3]);
}
