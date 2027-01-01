use std::time::Duration;

use cma_sandbox_ops::workspace_worker::{
    config::WorkspaceWorkerConfig,
    execution::pin_workspace_execution,
    execution_rules::{scoped_workspace_claim_matches, scoped_workspace_member_matches},
};
use layer2_core::sandbox::{ProvisioningExecution, SandboxStoreError, WorkspaceWorkLease};

use super::{runtime_authority_fixture, worker_custody::workspace_fixture};

#[test]
fn worker_configuration_preserves_defaults_and_lease_order() {
    let config = WorkspaceWorkerConfig::new("worker", "test");
    assert_eq!(config.holder, "worker");
    assert_eq!(config.deployment_id, "test");
    assert_eq!(config.lease_duration, Duration::from_secs(900));
    assert_eq!(config.retry_delay, Duration::from_secs(30));
    assert_eq!(config.custody_retry_delay, Duration::from_secs(1));
    assert!(!config.renewable_work);
    assert!(!config.prepare_observations);
    assert_eq!(config.execution.command_timeout_seconds, 600);
    assert_eq!(config.execution.total_timeout_seconds, 1800);
    assert_eq!(config.execution.clone_depth, 50);
    let execution = ProvisioningExecution {
        command_timeout_seconds: 180,
        total_timeout_seconds: 400,
        clone_depth: 23,
    };
    let ordinary = config.clone().with_execution(execution);
    assert_eq!(ordinary.lease_duration, Duration::from_secs(1860));
    assert_eq!(ordinary.execution, execution);
    let renewable = ordinary.with_replicas(true).with_execution(execution);
    assert_eq!(renewable.lease_duration, Duration::from_secs(15));
    assert!(renewable.renewable_work);
    let disabled = renewable
        .with_replicas(false)
        .with_prepare_observations(true);
    assert!(!disabled.renewable_work);
    assert_eq!(disabled.lease_duration, Duration::from_secs(15));
    assert!(disabled.prepare_observations);
    assert_eq!(
        disabled.with_execution(execution).lease_duration,
        Duration::from_secs(1860)
    );
}

#[test]
fn pending_delay_preserves_subsecond_limits() {
    let mut config = WorkspaceWorkerConfig::new("worker", "test");
    config.retry_delay = Duration::from_nanos(20);
    config.custody_retry_delay = Duration::from_nanos(21);
    assert_eq!(config.pending_delay(), Duration::from_nanos(20));
    config.custody_retry_delay = Duration::from_nanos(19);
    assert_eq!(config.pending_delay(), Duration::from_nanos(19));
}

#[test]
fn first_policy_pin_preserves_original_execution_and_refuses_foreign_claim() {
    let (sandbox, _) = runtime_authority_fixture();
    let mut workspace = workspace_fixture(&sandbox);
    workspace.work.lease = Some(WorkspaceWorkLease {
        holder: "worker".into(),
        fence: 3,
        expires_at: "2026-09-05T00:00:30Z".into(),
    });
    let execution = ProvisioningExecution {
        command_timeout_seconds: 25,
        total_timeout_seconds: 80,
        clone_depth: 7,
    };
    assert!(matches!(
        pin_workspace_execution(&mut workspace, "other", execution),
        Err(SandboxStoreError::Conflict)
    ));
    assert!(workspace.work.execution.is_none());
    assert_eq!(
        pin_workspace_execution(&mut workspace, "worker", execution).unwrap(),
        Some(1)
    );
    assert_eq!(workspace.revision, 2);
    assert_eq!(workspace.work.execution, Some(execution));
    assert_eq!(
        pin_workspace_execution(&mut workspace, "other", ProvisioningExecution::default()).unwrap(),
        None
    );
    assert_eq!(workspace.work.execution, Some(execution));
    workspace.work.execution = None;
    workspace.revision = u64::MAX;
    assert!(matches!(
        pin_workspace_execution(&mut workspace, "worker", execution),
        Err(SandboxStoreError::Conflict)
    ));
}

#[test]
fn scoped_dispatch_requires_the_same_candidate_and_member() {
    let requested = ("workspace", "sandbox");
    assert!(scoped_workspace_claim_matches(
        requested,
        requested,
        Some("worker"),
        "worker"
    ));
    assert!(!scoped_workspace_claim_matches(
        requested,
        ("workspace", "foreign"),
        Some("worker"),
        "worker"
    ));
    assert!(!scoped_workspace_claim_matches(
        requested, requested, None, "worker"
    ));
    assert!(!scoped_workspace_claim_matches(
        requested,
        requested,
        Some("worker"),
        "successor"
    ));
    assert!(scoped_workspace_member_matches("worker", "worker"));
    assert!(!scoped_workspace_member_matches("worker", "successor"));
}

#[tokio::test]
async fn publishes_only_the_first_policy_under_the_original_claim() {
    use cma_sandbox_ops::workspace_worker::execution_publication::publish_workspace_execution;
    use layer2_core::{
        rfc3339_at,
        sandbox::store::{
            InMemorySandboxStore, SandboxStore, WorkspaceStore, WorkspaceWorkerStore,
        },
    };
    use std::{cell::Cell, time::SystemTime};

    let (mut parent, _) = runtime_authority_fixture();
    parent.revision = 1;
    let workspace = workspace_fixture(&parent);
    let store = InMemorySandboxStore::default();
    store.create_sandbox(parent).await.unwrap();
    store.create_workspace(workspace.clone()).await.unwrap();
    let now = SystemTime::now();
    let claimed = store
        .claim_workspace_work(
            &workspace.id,
            "original",
            rfc3339_at(now),
            rfc3339_at(now + Duration::from_secs(60)),
        )
        .await
        .unwrap()
        .unwrap();
    let execution = ProvisioningExecution {
        command_timeout_seconds: 25,
        total_timeout_seconds: 80,
        clone_depth: 7,
    };

    let refused =
        publish_workspace_execution(&store, claimed.clone(), "foreign", execution, |_, _| {
            panic!("a foreign claim cannot publish")
        })
        .await;
    assert!(matches!(refused, Err(SandboxStoreError::Conflict)));
    assert_eq!(
        store.get_workspace(&claimed.id).await.unwrap(),
        Some(claimed.clone())
    );

    let writes = Cell::new(0);
    let pinned = publish_workspace_execution(
        &store,
        claimed.clone(),
        "original",
        execution,
        |proposed, error| {
            assert_eq!(proposed.revision, claimed.revision + 1);
            assert_eq!(proposed.work.execution, Some(execution));
            assert_eq!(proposed.work.lease, claimed.work.lease);
            assert!(error.is_none());
            writes.set(writes.get() + 1);
        },
    )
    .await
    .unwrap();
    assert_eq!(writes.get(), 1);
    assert_eq!(
        store.get_workspace(&claimed.id).await.unwrap(),
        Some(pinned.clone())
    );

    let reused = publish_workspace_execution(
        &store,
        pinned.clone(),
        "original",
        ProvisioningExecution::default(),
        |_, _| panic!("an already-pinned Workspace keeps its original policy"),
    )
    .await
    .unwrap();
    assert_eq!(reused, pinned);
    assert_eq!(
        store.get_workspace(&claimed.id).await.unwrap(),
        Some(reused)
    );
}

#[test]
fn execution_route_uses_the_original_workspace_status() {
    use cma_sandbox_ops::workspace_worker::execution_rules::{
        workspace_execution_route, WorkspaceExecutionRoute,
    };
    use layer2_core::sandbox::WorkspaceStatus;

    for (status, expected) in [
        (
            WorkspaceStatus::Preparing,
            WorkspaceExecutionRoute::Initialize,
        ),
        (WorkspaceStatus::Removing, WorkspaceExecutionRoute::Remove),
        (WorkspaceStatus::Ready, WorkspaceExecutionRoute::Conflict),
        (WorkspaceStatus::Failed, WorkspaceExecutionRoute::Conflict),
        (WorkspaceStatus::Removed, WorkspaceExecutionRoute::Conflict),
    ] {
        assert_eq!(workspace_execution_route(status), expected);
    }
}

#[tokio::test]
async fn scoped_dispatch_qualifies_the_original_store_claim() {
    use cma_sandbox_ops::workspace_worker::scoped_dispatch::qualify_scoped_workspace_claim;
    use layer2_core::{agent_ownership::ScopedCandidate, WorkspaceId};
    use std::future::ready;

    let (sandbox, _) = runtime_authority_fixture();
    let mut original = workspace_fixture(&sandbox);
    original.work.lease = Some(WorkspaceWorkLease {
        holder: "original".into(),
        fence: 3,
        expires_at: "2026-09-05T00:00:30Z".into(),
    });
    let candidate = ScopedCandidate {
        id: original.clone(),
        sandbox_id: original.sandbox_id.clone(),
        shard_id: 3,
        placement_revision: 9,
    };
    let result =
        qualify_scoped_workspace_claim(&candidate, "original", ready(Ok(Some(original.clone()))))
            .await;
    assert_eq!(result.unwrap(), Some(original.clone()));
    assert!(
        qualify_scoped_workspace_claim(&candidate, "original", ready(Ok(None)))
            .await
            .unwrap()
            .is_none()
    );

    let mut foreign = original;
    foreign.id = WorkspaceId("foreign".into());
    for (row, holder) in [(candidate.id.clone(), "successor"), (foreign, "original")] {
        assert!(matches!(
            qualify_scoped_workspace_claim(&candidate, holder, ready(Ok(Some(row)))).await,
            Err(SandboxStoreError::Corrupt(message)) if message == "Workspace claim changed identity or holder"
        ));
    }
}

#[tokio::test(start_paused = true)]
async fn dispatch_keeps_the_page_order_and_the_first_store_error() {
    use cma_sandbox_ops::workspace_worker::scoped_dispatch::{
        read_scoped_workspace_candidates, run_scoped_workspace_page,
    };
    use layer2_core::{
        agent_ownership::{ScopedCandidate, ScopedCursor, WorkScope, PROTOCOL_VERSION},
        sandbox::store::{InMemorySandboxStore, SandboxStore, WorkspaceStore},
        sandbox_shard_id, WorkspaceId,
    };
    use std::{cell::RefCell, future::ready, time::SystemTime};

    let store = InMemorySandboxStore::default();
    let mut after = Some(ScopedCursor {
        placement_revision: 8,
        after: ("previous".into(), WorkspaceId("cursor".into())),
    });
    let no_scope =
        read_scoped_workspace_candidates(&store, None, &mut after, SystemTime::UNIX_EPOCH)
            .await
            .unwrap();
    assert!(no_scope.is_empty());
    assert!(after.is_none());

    let (mut sandbox, _) = runtime_authority_fixture();
    sandbox.revision = 1;
    let base = workspace_fixture(&sandbox);
    let buckets = [sandbox_shard_id(sandbox.id.as_str())];
    store.create_sandbox(sandbox).await.unwrap();
    store.create_workspace(base.clone()).await.unwrap();
    let scope = |revision| WorkScope {
        member_instance_id: "original",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: revision,
    };
    let mut after = Some(ScopedCursor {
        placement_revision: 8,
        after: (base.work.ready_at.clone(), base.id.clone()),
    });
    let at = SystemTime::now();
    let reopened = read_scoped_workspace_candidates(&store, Some(scope(9)), &mut after, at)
        .await
        .unwrap();
    assert_eq!(reopened.len(), 1);
    assert_eq!(reopened[0].id.id, base.id);
    assert_eq!(reopened[0].placement_revision, 9);
    assert!(after.is_none());
    after = Some(ScopedCursor {
        placement_revision: 9,
        after: (base.work.ready_at.clone(), base.id.clone()),
    });
    let no_more = read_scoped_workspace_candidates(&store, Some(scope(9)), &mut after, at)
        .await
        .unwrap();
    assert!(no_more.is_empty());
    assert!(after.is_none());

    for failing in [true, false] {
        let calls = RefCell::new(Vec::new());
        let collect = || {
            (0..5)
                .map(|ordinal| ScopedCandidate {
                    id: base.clone(),
                    sandbox_id: base.sandbox_id.clone(),
                    shard_id: ordinal,
                    placement_revision: 9,
                })
                .collect()
        };
        let result = run_scoped_workspace_page(
            SystemTime::UNIX_EPOCH,
            async {
                calls.borrow_mut().push(9_u16);
                Ok(collect())
            },
            |candidate, at| {
                assert_eq!(at, SystemTime::UNIX_EPOCH);
                let ordinal = candidate.shard_id;
                calls.borrow_mut().push(ordinal);
                ready(match (ordinal, failing) {
                    (1, true) => Err(SandboxStoreError::NotFound),
                    (3, true) => Err(SandboxStoreError::Conflict),
                    (2 | 4, _) => Ok(true),
                    _ => Ok(false),
                })
            },
        )
        .await;
        if failing {
            assert!(matches!(result, Err(SandboxStoreError::NotFound)));
        } else {
            assert_eq!(result.unwrap(), 2);
        }
        assert_eq!(calls.into_inner(), [9, 0, 1, 2, 3, 4]);
    }
}

#[test]
fn renewable_store_diagnostic_retains_original_classes() {
    use cma_sandbox_ops::workspace_worker::renewable_claim::workspace_store_result;
    for (error, expected) in [
        (None, "committed"),
        (Some(SandboxStoreError::Conflict), "conflict"),
        (
            Some(SandboxStoreError::Unavailable("store".into())),
            "unavailable",
        ),
        (Some(SandboxStoreError::NotFound), "not_found"),
        (Some(SandboxStoreError::Corrupt("store".into())), "corrupt"),
        (Some(SandboxStoreError::InvalidPage), "other"),
    ] {
        assert_eq!(workspace_store_result(error.as_ref()), expected);
    }
}

#[tokio::test]
async fn renewable_dispatch_pins_the_policy_under_the_original_claim() {
    use cma_sandbox_ops::workspace_worker::{
        execution_publication::publish_workspace_execution,
        execution_rules::workspace_claim_pins_execution, renewable_claim::run_renewable_workspace,
    };
    use layer2_core::{
        rfc3339_at,
        sandbox::{
            store::{InMemorySandboxStore, SandboxStore, WorkspaceStore, WorkspaceWorkerStore},
            WorkspaceStatus,
        },
    };
    use std::sync::Mutex;
    use std::time::SystemTime;
    use tokio::time::Instant;

    for (status, expected) in [
        (WorkspaceStatus::Preparing, true),
        (WorkspaceStatus::Removing, false),
        (WorkspaceStatus::Ready, false),
        (WorkspaceStatus::Failed, false),
        (WorkspaceStatus::Removed, false),
    ] {
        assert_eq!(workspace_claim_pins_execution(status), expected);
    }

    for dispatch in [false, true] {
        let (mut parent, _) = runtime_authority_fixture();
        parent.revision = 1;
        let workspace = workspace_fixture(&parent);
        let store = InMemorySandboxStore::default();
        store.create_sandbox(parent).await.unwrap();
        store.create_workspace(workspace.clone()).await.unwrap();
        let now = SystemTime::now();
        let started = Instant::now();
        let claimed = store
            .claim_workspace_work(
                &workspace.id,
                "original",
                rfc3339_at(now),
                rfc3339_at(now + Duration::from_secs(60)),
            )
            .await
            .unwrap()
            .unwrap();
        let execution = ProvisioningExecution {
            command_timeout_seconds: 25,
            total_timeout_seconds: 80,
            clone_depth: 7,
        };
        let events = Mutex::new(Vec::new());
        let ran = run_renewable_workspace(
            &store,
            claimed.clone(),
            now,
            started,
            &|| dispatch,
            |workspace| {
                events.lock().unwrap().push("pin");
                publish_workspace_execution(
                    &store,
                    workspace,
                    "original",
                    execution,
                    |saved, error| {
                        assert_eq!(saved.revision, claimed.revision + 1);
                        assert!(error.is_none());
                    },
                )
            },
            |workspace, original_at| {
                events.lock().unwrap().push("execute");
                assert_eq!(workspace.work.execution, Some(execution));
                assert_eq!(workspace.revision, claimed.revision + 1);
                assert_eq!(original_at, now);
                std::future::ready(Ok(()))
            },
        )
        .await
        .unwrap();
        assert_eq!(ran, dispatch);
        assert_eq!(
            *events.lock().unwrap(),
            if dispatch {
                &["pin", "execute"][..]
            } else {
                &[][..]
            }
        );
        let saved = store.get_workspace(&workspace.id).await.unwrap().unwrap();
        assert_eq!(saved.work.execution, dispatch.then_some(execution));
    }
}
