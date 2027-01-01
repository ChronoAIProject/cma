use super::*;
use crate::sandbox::lifecycle::MajorOpKind;
use crate::sandbox::lifecycle_tests::lease;

#[tokio::test]
async fn owner_stop_replays_only_an_exact_retiring_parent_stop() {
    let store = ready_store(1).await;
    let original = created(
        store
            .admit_agent(admission("retirement-stop"))
            .await
            .unwrap(),
    )
    .agent;
    let pending = store
        .schedule_agent_stop(stop_request(&original, AgentStopReason::SandboxRetired))
        .await
        .unwrap()
        .into_agent();
    let owner_stop = stop_request(&original, AgentStopReason::Owner);
    assert_eq!(
        store
            .schedule_agent_stop(owner_stop.clone())
            .await
            .unwrap_err(),
        AgentControlStoreError::StopReasonConflict
    );
    {
        let mut state = store.lock();
        let sandbox = state.domain.sandboxes.get_mut(&original.sandbox_id).unwrap();
        let retirement = lease(
            sandbox.operation_lease(),
            "retirement-stop-parent",
            MajorOpKind::RetireSandbox,
            MINUTE,
        );
        sandbox.begin_retirement(MINUTE.into(), retirement).unwrap();
    }
    assert_eq!(
        pending.operation_lease().unwrap().op_kind,
        MajorOpKind::StopAgent,
    );
    assert_eq!(
        store.schedule_agent_stop(owner_stop.clone()).await.unwrap(),
        AgentControlResult::Existing(pending.clone()),
    );
    assert_eq!(store.get_agent(&original.id).await.unwrap(), Some(pending));
    let mut wrong_parent = owner_stop.clone();
    wrong_parent.target.sandbox_id = SandboxId::generate();
    assert_eq!(
        store.schedule_agent_stop(wrong_parent).await.unwrap_err(),
        AgentControlStoreError::Conflict
    );
    let mut foreign = owner_stop;
    foreign.target.owner = SubjectId::new("foreign");
    assert_eq!(
        store.schedule_agent_stop(foreign).await.unwrap_err(),
        AgentControlStoreError::NotFound
    );
}
