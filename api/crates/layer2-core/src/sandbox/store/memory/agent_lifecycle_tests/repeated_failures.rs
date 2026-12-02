use super::*;
use crate::sandbox::event::AgentPreparationStage;
use crate::sandbox::store::{
    plan_agent_repeated_failure, validate_agent_repeated_failure, AgentRepeatedFailure,
    AgentWorkMutation, SandboxStore, SandboxStoreError, WorkspaceStore,
};
use crate::sandbox::{Agent, AgentLogEntry, TypedFailure};

use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use std::time::{Duration, SystemTime};

async fn admit_retry_agent(key: &str) -> (super::super::InMemorySandboxStore, Agent) {
    let store = ready_store(1).await;
    let mut request = admission(key);
    let workspace = store
        .get_workspace(&request.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let mut sandbox = store
        .get_sandbox(&workspace.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let revision = sandbox.revision;
    super::super::startup_commands::bind_fixture_runtime(&mut sandbox);
    sandbox.revision += 1;
    store.save_sandbox(revision, sandbox).await.unwrap();
    request.event_at = crate::rfc3339_at(SystemTime::now());
    let creation = created(store.admit_agent(request).await.unwrap());
    (store, creation.agent)
}

async fn claim(
    store: &super::super::InMemorySandboxStore,
    agent: &Agent,
    now: SystemTime,
) -> (Agent, ActiveOpLease) {
    let claim = claim_startup(store, agent, "worker", now)
        .await
        .expect("eligible numbered Startup operation");
    assert_eq!(claim.lease.op_kind, MajorOpKind::StartAgent);
    assert_eq!(claim.lease.owner_member, "worker");
    assert_eq!(claim.agent.operation_lease(), Some(&claim.lease));
    assert_eq!(claim.agent.operation_fence(), claim.lease.op_fence);
    (claim.agent, claim.lease)
}

async fn ordinary(
    store: &super::super::InMemorySandboxStore,
    current: &Agent,
    lease: &ActiveOpLease,
    now: SystemTime,
    class: &str,
) -> AgentWorkMutation {
    let tail = store
        .agent_log_entry(&current.id, current.conversation.last_seq)
        .await
        .unwrap()
        .unwrap();
    let mut mutation = AgentWorkMutation::plan_scoped_retry(
        current,
        lease,
        Some(&tail),
        Some(&tail),
        &crate::rfc3339_at(now),
        &crate::rfc3339_at(now + Duration::from_secs(1)),
    )
    .unwrap();
    mutation.agent.conversation.last_seq += 1;
    mutation
        .agent_logs
        .push(AgentLogKind::InitialPreparationFailed {
            stage: AgentPreparationStage::AddWorktree,
            failure: TypedFailure {
                class: class.into(),
                detail: "temporary failure".into(),
            },
        });
    mutation
}

fn repeat(
    current: &Agent,
    marker: &AgentLogEntry,
    lease: &ActiveOpLease,
    now: SystemTime,
) -> AgentRepeatedFailure {
    plan_agent_repeated_failure(
        current,
        Some(marker),
        "runtime_unavailable",
        &lease.owner_member,
        lease.op_fence,
        &crate::rfc3339_at(now),
        &crate::rfc3339_at(now + Duration::from_secs(1)),
    )
    .unwrap()
    .unwrap()
}

async fn retained_failure(
    store: &super::super::InMemorySandboxStore,
    agent: &Agent,
) -> (Agent, ActiveOpLease, AgentLogEntry, SystemTime) {
    let now = SystemTime::now();
    let (first, lease) = claim(store, agent, now).await;
    let mutation = ordinary(store, &first, &lease, now, "runtime_unavailable").await;
    store.commit_agent_work(mutation).await.unwrap();

    let retry_at = now + ActiveOpLease::LEASE_DURATION + Duration::from_secs(1);
    let (current, retry_lease) = claim(store, &first, retry_at).await;
    assert_eq!(retry_lease.op_id, lease.op_id);
    assert_eq!(retry_lease.originating_fence(), lease.originating_fence());
    assert!(retry_lease.op_fence > lease.op_fence);
    let marker = store
        .agent_log_entry(&current.id, current.conversation.last_seq)
        .await
        .unwrap()
        .unwrap();
    (current, retry_lease, marker, retry_at)
}

#[tokio::test]
async fn repeated_failure_preserves_history_and_fences_every_metadata_change() {
    let (store, agent) = admit_retry_agent("repeat").await;
    let (current, lease, marker, now) = retained_failure(&store, &agent).await;
    let retry = repeat(&current, &marker, &lease, now);
    let history = store.agent_log(&current.id, 0, 10).await.unwrap();
    let persisted = store.get_agent(&current.id).await.unwrap().unwrap();
    assert_eq!(persisted.operation_lease(), Some(&lease));
    assert!(store.lock().agents[&current.id].operation_lease().is_none());
    assert_eq!(persisted.revision, current.revision);
    assert_eq!(
        persisted.conversation.last_seq,
        current.conversation.last_seq
    );
    assert_eq!(
        retry.mutation.agent.conversation.last_seq,
        current.conversation.last_seq
    );
    assert_eq!(
        retry.mutation.agent.work.attempts,
        current.work.attempts + 1
    );
    assert_eq!(retry.mutation.agent.revision, current.revision + 1);
    assert_eq!(retry.mutation.agent.operation_lease(), Some(&lease));
    assert_eq!(retry.mutation.agent.operation_fence(), lease.op_fence);
    assert_eq!(
        retry.mutation.agent.work.ready_at,
        crate::rfc3339_at(now + Duration::from_secs(1))
    );
    assert!(retry.mutation.agent_logs.is_empty());
    assert_eq!(retry.mutation.agent.work.receipts, current.work.receipts);
    assert_eq!(
        retry.mutation.agent.work.cleanup_debt,
        current.work.cleanup_debt
    );
    for variant in 0..10 {
        let mut invalid = retry.clone();
        match variant {
            0 => invalid.mutation.expected_agent_revision -= 1,
            1 => invalid.mutation.agent.revision += 1,
            2 => invalid.mutation.fence += 1,
            3 => invalid.mutation.agent.work.attempts += 1,
            4 => invalid.mutation.agent.conversation.last_seq += 1,
            5 => invalid.marker.seq -= 1,
            6 => invalid.mutation.agent_logs.push(marker.kind.clone()),
            7 => invalid.mutation.holder = "stale".into(),
            8 => {
                let expired = now + ActiveOpLease::LEASE_DURATION + Duration::from_secs(1);
                invalid.mutation.appended_at = crate::rfc3339_at(expired);
                invalid.mutation.agent.updated_at = invalid.mutation.appended_at.clone();
                invalid.mutation.agent.work.ready_at =
                    crate::rfc3339_at(expired + Duration::from_secs(1));
            }
            _ => {
                if let AgentLogKind::InitialPreparationFailed { failure, .. } =
                    &mut invalid.marker.kind
                {
                    failure.class = "different".into();
                }
            }
        }
        assert_eq!(
            store
                .commit_agent_work_repeated_failure(invalid, None)
                .await,
            Err(SandboxStoreError::Conflict),
            "variant {variant}"
        );
        assert_eq!(
            store.get_agent(&current.id).await.unwrap(),
            Some(persisted.clone())
        );
        assert_eq!(store.agent_log(&current.id, 0, 10).await.unwrap(), history);
    }
    // The ordinary publisher requires explicit evidence to omit a repeated diagnostic.
    assert_eq!(
        store.commit_agent_work(retry.mutation.clone()).await,
        Err(SandboxStoreError::Conflict)
    );
    store
        .commit_agent_work_repeated_failure(retry.clone(), None)
        .await
        .unwrap();
    let published = retry.mutation.agent.clone();
    assert_eq!(published.operation_lease(), Some(&lease));
    assert_eq!(published.operation_fence(), lease.op_fence);
    let mut stored = published.clone();
    stored.hydrate_operation_lease(None);
    assert_eq!(store.lock().agents[&current.id], stored);
    assert_eq!(
        store.get_agent(&current.id).await.unwrap(),
        Some(published.clone())
    );
    assert_eq!(
        store
            .agent_log_entry(&current.id, current.conversation.last_seq)
            .await
            .unwrap(),
        Some(marker.clone())
    );
    assert_eq!(
        store.commit_agent_work_repeated_failure(retry, None).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(store.get_agent(&current.id).await.unwrap(), Some(published));

    assert_eq!(store.agent_log(&current.id, 0, 10).await.unwrap(), history);
    let next_at = now + ActiveOpLease::LEASE_DURATION + Duration::from_secs(1);
    let (next, next_lease) = claim(&store, &current, next_at).await;
    assert!(plan_agent_repeated_failure(
        &next,
        Some(&marker),
        "different",
        &next_lease.owner_member,
        next_lease.op_fence,
        &crate::rfc3339_at(next_at),
        &crate::rfc3339_at(next_at + Duration::from_secs(1)),
    )
    .unwrap()
    .is_none());
    let changed = ordinary(&store, &next, &next_lease, next_at, "different").await;
    let changed_kind = changed.agent_logs[0].clone();
    store.commit_agent_work(changed).await.unwrap();
    let full_history = store.agent_log(&current.id, 0, 10).await.unwrap();
    assert_eq!(&full_history[..history.len()], history.as_slice());
    let [appended] = &full_history[history.len()..] else {
        panic!("expected one new failure entry");
    };
    assert_eq!(appended.seq, current.conversation.last_seq + 1);
    assert_eq!(appended.kind, changed_kind);
}

#[tokio::test]
async fn repeated_failure_requires_same_stage_class_and_exact_snapshot_tail() {
    let (store, agent) = admit_retry_agent("repeat-marker").await;
    let (current, lease, marker, now) = retained_failure(&store, &agent).await;
    let retry = repeat(&current, &marker, &lease, now);
    let at = crate::rfc3339_at(now);
    let due = crate::rfc3339_at(now + Duration::from_secs(1));
    for variant in 0..6 {
        let mut tail = marker.clone();
        match variant {
            0 => tail.agent_id = crate::AgentId("different".into()),
            1 => tail.seq -= 1,
            2 => {
                tail.kind = AgentLogKind::ConversationOpened {
                    conversation_id: "different".into(),
                    runtime_generation: 1,
                }
            }
            3 => {
                if let AgentLogKind::InitialPreparationFailed { stage, .. } = &mut tail.kind {
                    *stage = AgentPreparationStage::PublishReady;
                }
            }
            4 => {
                if let AgentLogKind::InitialPreparationFailed { failure, .. } = &mut tail.kind {
                    failure.class = "different".into();
                }
            }
            _ => {
                if let AgentLogKind::InitialPreparationFailed { failure, .. } = &mut tail.kind {
                    failure.detail.push('!');
                }
            }
        }
        assert_eq!(
            validate_agent_repeated_failure(&current, &retry.mutation, &marker, Some(&tail)),
            Err(SandboxStoreError::Conflict)
        );
        if variant < 5 {
            assert!(plan_agent_repeated_failure(
                &current,
                Some(&tail),
                "runtime_unavailable",
                &lease.owner_member,
                lease.op_fence,
                &at,
                &due
            )
            .unwrap()
            .is_none());
        }
    }
    assert_eq!(
        validate_agent_repeated_failure(&current, &retry.mutation, &marker, None),
        Err(SandboxStoreError::Conflict)
    );
    assert!(plan_agent_repeated_failure(
        &current,
        None,
        "runtime_unavailable",
        &lease.owner_member,
        lease.op_fence,
        &at,
        &due
    )
    .unwrap()
    .is_none());
    for reserved in [
        crate::sandbox::store::AGENT_LOG_CAPACITY_FAILURE,
        crate::sandbox::store::AGENT_RUNTIME_LEDGER_HOLD,
    ] {
        let mut tail = marker.clone();
        if let AgentLogKind::InitialPreparationFailed { failure, .. } = &mut tail.kind {
            failure.class = reserved.into();
        }
        assert!(plan_agent_repeated_failure(
            &current,
            Some(&tail),
            reserved,
            "worker",
            retry.mutation.fence,
            MINUTE,
            TWO_MINUTES
        )
        .unwrap()
        .is_none());
    }
}
