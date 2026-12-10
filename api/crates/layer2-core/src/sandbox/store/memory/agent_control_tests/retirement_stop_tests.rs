use super::*;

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
    store
        .lock()
        .sandboxes
        .get_mut(&original.sandbox_id)
        .unwrap()
        .begin_retirement(MINUTE.into())
        .unwrap();
    for step in [
        AgentWorkStep::FenceInteraction,
        AgentWorkStep::CloseProcess,
        AgentWorkStep::PublishStopped,
    ] {
        let mut stopping = pending.clone();
        stopping.work.schedule(step, MINUTE.into());
        replace_agent(&store, stopping.clone());
        assert_eq!(
            store.schedule_agent_stop(owner_stop.clone()).await.unwrap(),
            AgentControlResult::Existing(stopping.clone())
        );
        assert_eq!(store.get_agent(&original.id).await.unwrap(), Some(stopping));
    }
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
