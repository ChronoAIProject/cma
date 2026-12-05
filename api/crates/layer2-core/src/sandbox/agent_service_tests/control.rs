use crate::profiles::ProfileVisibility;
use crate::sandbox::store::{AgentControlStoreError, AgentStore};
use crate::AgentId;

use super::super::*;
use super::fixtures::*;

async fn create_starting_agent() -> (
    std::sync::Arc<AgentService>,
    std::sync::Arc<crate::sandbox::store::InMemorySandboxStore>,
    Agent,
) {
    let (service, store, _, reference) = setup(
        SandboxStatus::Active,
        WorkspaceStatus::Ready,
        1,
        "owner",
        ProfileVisibility::Private,
    )
    .await;
    let agent = service
        .create(
            &caller("owner", true),
            &workspace(WorkspaceStatus::Ready).id,
            request(reference, AgentOrigin::Manual),
        )
        .await
        .unwrap();
    (service, store, agent)
}

#[tokio::test]
async fn agent_control_service_authorizes_before_lookup_and_hides_missing_or_foreign_agents() {
    let (service, _, agent) = create_starting_agent().await;
    let denied = caller("owner", false);
    let missing = AgentId("agt_missing".into());
    assert_eq!(
        service
            .stop(&denied, &missing, AgentStopReason::Owner)
            .await,
        Err(AgentServiceError::Forbidden)
    );
    assert_eq!(
        service.delete(&denied, &agent.id).await,
        Err(AgentServiceError::Forbidden)
    );

    let stranger = caller("stranger", true);
    assert_eq!(
        service
            .stop(&stranger, &agent.id, AgentStopReason::Owner)
            .await,
        Err(AgentServiceError::NotFound)
    );
    assert_eq!(
        service.delete(&stranger, &agent.id).await,
        Err(AgentServiceError::NotFound)
    );
    assert_eq!(
        service
            .stop(&caller("owner", true), &missing, AgentStopReason::Owner)
            .await,
        Err(AgentServiceError::NotFound)
    );
}

#[tokio::test]
async fn agent_control_service_stop_replays_and_does_not_overwrite_reason() {
    let (service, store, agent) = create_starting_agent().await;
    let owner = caller("owner", true);
    let scheduled = service
        .stop(&owner, &agent.id, AgentStopReason::Owner)
        .await
        .unwrap();
    assert_eq!(scheduled.status, AgentStatus::Stopping);
    assert_eq!(scheduled.stopped_at, None);
    assert_eq!(scheduled.stop_reason, None);
    assert_eq!(
        scheduled.requested_stop_reason,
        Some(AgentStopReason::Owner)
    );
    assert_eq!(
        scheduled.operation_lease().unwrap().op_kind,
        crate::sandbox::lifecycle::MajorOpKind::StopAgent,
    );
    assert_eq!(
        service
            .stop(&owner, &agent.id, AgentStopReason::Owner)
            .await
            .unwrap(),
        scheduled
    );
    assert_eq!(
        service
            .stop(&owner, &agent.id, AgentStopReason::Operator)
            .await,
        Err(AgentServiceError::StopReasonConflict)
    );
    assert_eq!(
        store.get_agent(&agent.id).await.unwrap(),
        Some(scheduled.clone())
    );

    let mut stopped = scheduled.clone();
    stopped.work.settle(NOW.into());
    stopped
        .transition(
            AgentStatus::Stopped,
            NOW.into(),
            Some(AgentStopReason::Owner),
        )
        .unwrap();
    store
        .save_agent(scheduled.revision, stopped.clone())
        .await
        .unwrap();
    assert_eq!(
        service
            .stop(&owner, &agent.id, AgentStopReason::Owner)
            .await,
        Ok(stopped.clone())
    );
    assert_eq!(
        service
            .stop(&owner, &agent.id, AgentStopReason::Operator)
            .await,
        Err(AgentServiceError::StopReasonConflict)
    );

    let deleting = service.delete(&owner, &stopped.id).await.unwrap();
    assert_eq!(deleting.status, AgentStatus::Deleting);
    assert_eq!(deleting.deleted_at, None);
    assert_eq!(
        deleting.operation_lease().unwrap().op_kind,
        crate::sandbox::lifecycle::MajorOpKind::DeleteAgent,
    );
    assert_eq!(service.delete(&owner, &stopped.id).await.unwrap(), deleting);
}

#[tokio::test]
async fn agent_control_service_fences_interaction_before_a_stop_response() {
    let (_, store, profiles, reference) = setup(
        SandboxStatus::Active,
        WorkspaceStatus::Ready,
        1,
        "owner",
        ProfileVisibility::Private,
    )
    .await;
    let runtimes = TestAgentRuntimeRegistry::new(true);
    let service = AgentService::new(store, profiles, runtimes.clone(), agent_capabilities());
    let agent = service
        .create(
            &caller("owner", true),
            &workspace(WorkspaceStatus::Ready).id,
            request(reference, AgentOrigin::Manual),
        )
        .await
        .unwrap();
    let target = AgentRuntimeTarget {
        agent_id: agent.id.clone(),
        conversation_id: "conversation-before-stop".into(),
        runtime_generation: 1,
    };
    assert!(runtimes.resolve(&target).await.is_ok());

    let stopped = service
        .stop(&caller("owner", true), &agent.id, AgentStopReason::Owner)
        .await
        .unwrap();
    assert!(matches!(
        runtimes.resolve(&target).await,
        Err(AgentRuntimeError::NotFound)
    ));
    assert_eq!(
        runtimes.fences(),
        [(agent.id.clone(), stopped.work.next_fence)]
    );

    service
        .stop(&caller("owner", true), &agent.id, AgentStopReason::Owner)
        .await
        .unwrap();
    assert_eq!(runtimes.fences().len(), 2);
}

#[tokio::test]
async fn agent_control_service_delete_refuses_a_ready_agent_until_stopped() {
    let (service, store, starting) = create_starting_agent().await;
    let owner = caller("owner", true);
    let mut ready = starting.clone();
    ready.conversation.conversation_id = Some("ready-conversation".into());
    ready.conversation.runtime_generation = Some(1);
    ready.work.settle(NOW.into());
    ready
        .transition(AgentStatus::Ready, NOW.into(), None)
        .unwrap();
    store
        .save_agent(starting.revision, ready.clone())
        .await
        .unwrap();
    assert_eq!(
        service.delete(&owner, &ready.id).await,
        Err(AgentServiceError::StatusConflict {
            status: AgentStatus::Ready
        })
    );
    assert_eq!(store.get_agent(&ready.id).await.unwrap(), Some(ready));

    let (service, store, starting) = create_starting_agent().await;
    let mut failed = starting.clone();
    failed
        .fail(
            TypedFailure {
                class: "startup_failed".into(),
                detail: "startup failed".into(),
            },
            NOW.into(),
        )
        .unwrap();
    failed.work.settle(NOW.into());
    store
        .save_agent(starting.revision, failed.clone())
        .await
        .unwrap();
    let deleting = service.delete(&owner, &failed.id).await.unwrap();
    assert_eq!(deleting.status, AgentStatus::Deleting);
    assert_eq!(
        deleting.operation_lease().unwrap().op_kind,
        crate::sandbox::lifecycle::MajorOpKind::DeleteAgent,
    );

    let (service, store, mut conflicted) = create_starting_agent().await;
    conflicted.status = AgentStatus::Stopped;
    conflicted.stopped_at = Some(NOW.into());
    conflicted.stop_reason = Some(AgentStopReason::Owner);
    conflicted.hydrate_operation_lease(crate::sandbox::lifecycle::ActiveOpLease::successor(
        None,
        format!("restart:{}", conflicted.id),
        crate::sandbox::lifecycle::MajorOpKind::RestartAgent,
        "fixture-member".into(),
        i64::try_from(crate::seconds_from_rfc3339(NOW).unwrap()).unwrap() * 1_000,
    ));
    conflicted.revision += 1;
    store
        .save_agent(conflicted.revision - 1, conflicted.clone())
        .await
        .unwrap();
    assert_eq!(
        service.delete(&caller("owner", true), &conflicted.id).await,
        Err(AgentServiceError::WorkConflict {
            op_kind: crate::sandbox::lifecycle::MajorOpKind::RestartAgent
        })
    );
}

#[test]
fn agent_control_service_error_codes_and_store_errors_are_stable() {
    let cases = [
        (
            AgentServiceError::StatusConflict {
                status: AgentStatus::Failed,
            },
            "agent_status_conflict",
        ),
        (
            AgentServiceError::WorkConflict {
                op_kind: crate::sandbox::lifecycle::MajorOpKind::DeleteAgent,
            },
            "agent_work_conflict",
        ),
        (
            AgentServiceError::StopReasonConflict,
            "agent_stop_reason_conflict",
        ),
        (AgentServiceError::ControlConflict, "agent_control_conflict"),
    ];
    for (error, code) in cases {
        assert_eq!(error.code(), code);
    }
    assert_eq!(
        AgentControlStoreError::StatusConflict {
            status: AgentStatus::Stopped
        }
        .to_string(),
        "agent status does not permit the requested control operation: Stopped"
    );
}
