//! Real transaction roots must retain known-aborted WorkAuthority driver errors.
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::sandbox_mongo::{
    commit_transaction, is_transient, CommitOutcome, MongoSandboxStore,
};
use crate::store::sandbox_mongo_integration_tests::{
    sandbox_lifecycle_tests::{
        active_pause_fixture, assert_parked_cohort, ready_offline_publication, stage_pause_in_scope,
    },
    work_lease_deadline,
};
use crate::store::sandbox_transactions::ApplyError;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, SandboxStatus};
use layer2_core::sandbox::store::{
    AgentLogStore, AgentStore, ClaimedWork, SandboxEventStore, SandboxLifecycleExecutionStore,
    SandboxLifecycleMutation, SandboxStore, SandboxStoreError, SandboxWorkerStore, WorkAuthority,
};
use layer2_core::sandbox::{Agent, Sandbox, SandboxEventKind};
use mongodb::{
    bson::{doc, Document},
    Client,
};
use std::time::Duration;
use tokio::time::Instant;
#[path = "authority_mongo_tests/fixture.rs"]
mod fixture;
#[path = "authority_mongo_tests/ledger_maintenance.rs"]
mod ledger_maintenance;
#[path = "authority_mongo_tests/purge.rs"]
mod purge;
#[path = "authority_mongo_tests/usage.rs"]
mod usage;
#[path = "authority_mongo_tests/workspace.rs"]
mod workspace;
use fixture::{now, Fixture};
const MINUTE: &str = "2026-09-05T00:01:00Z";

async fn publish(
    f: &Fixture,
    claimed: &Sandbox,
    parent: &Sandbox,
    scoped: bool,
    failures: i32,
    unknown_commit: bool,
) -> Result<(Sandbox, ActiveOpLease), SandboxStoreError> {
    WorkAuthority::new(
        ClaimedWork::Sandbox(Box::new(claimed.clone())),
        Instant::now(),
    )
    .run(
        async {
            f.fail(
                if unknown_commit {
                    "commitTransaction"
                } else {
                    "update"
                },
                failures,
                unknown_commit,
            )
            .await;
            let work = publish_pause_with_authority(f, parent);
            if scoped {
                crate::store::work_publication::scope(&f.store, work).await
            } else {
                work.await
            }
        },
        || async {
            f.independent
                .renew_sandbox_authority(claimed, &now(), &work_lease_deadline())
                .await
        },
    )
    .await
}

async fn publish_pause_with_authority(
    f: &Fixture,
    parent: &Sandbox,
) -> Result<(Sandbox, ActiveOpLease), SandboxStoreError> {
    use crate::store::work_publication::FenceError;

    for _ in 0..5 {
        let mut session = f.store.client.start_session().await.unwrap();
        let mut scope = TransactionScope::start(&mut session).await.unwrap();
        if let Err(error) = scope.fence_ordinary_work(&f.store).await {
            session.abort_transaction().await.unwrap();
            match error {
                FenceError::Driver(error) if is_transient(&error) => continue,
                other => return Err(other.into_domain()),
            }
        }
        return commit_staged_pause(f, scope, parent).await;
    }
    Err(SandboxStoreError::Conflict)
}

async fn commit_staged_pause(
    f: &Fixture,
    scope: TransactionScope<'_>,
    parent: &Sandbox,
) -> Result<(Sandbox, ActiveOpLease), SandboxStoreError> {
    let (session, next, lease) =
        stage_pause_in_scope(&f.store, scope, parent, "work-fence-pause", &now())
            .await
            .map_err(|error| match error {
                ApplyError::Domain(error) => error,
                ApplyError::Driver(error) => SandboxStoreError::Unavailable(error.to_string()),
            })?;
    match commit_transaction(session).await {
        CommitOutcome::Committed => Ok((next, lease)),
        CommitOutcome::Unknown(error) => {
            if f.independent.get_sandbox(&next.id).await? == Some(next.clone()) {
                Ok((next, lease))
            } else {
                Err(SandboxStoreError::Unavailable(error.to_string()))
            }
        }
        CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
            Err(SandboxStoreError::Unavailable(error.to_string()))
        }
    }
}

fn assert_fresh_transactions(commands: &[Document], count: usize) {
    assert_eq!(
        commands.len(),
        count,
        "each known abort needs a new transaction"
    );
    for (index, command) in commands.iter().enumerate() {
        assert_eq!(
            command
                .get_document("readConcern")
                .unwrap()
                .get_str("level")
                .unwrap(),
            "snapshot"
        );
        for earlier in &commands[..index] {
            assert!(
                command.get_document("lsid").unwrap() != earlier.get_document("lsid").unwrap()
                    || command.get_i64("txnNumber").unwrap()
                        != earlier.get_i64("txnNumber").unwrap(),
                "an aborted snapshot cannot be reused"
            );
        }
    }
}

async fn known_abort_at_work_authority_fence_retries_fresh_and_publishes_children_once_case(
    scoped: bool,
) {
    let f = Fixture::new().await;
    let claimed = f.claimed_authority().await;
    let (parent, agents) = active_pause_fixture(&f.independent, "work_fence").await;
    let result = publish(&f, &claimed, &parent, scoped, 1, false).await;
    f.clear().await;
    let starts = f.starts();
    let (next, lease) =
        result.expect("known-aborted WorkAuthority fence must retry the lifecycle transaction");
    assert_fresh_transactions(&starts, 2);
    assert_eq!(next.in_flight_operation(), Some(&lease));
    assert_eq!(
        f.independent.get_sandbox(&parent.id).await.unwrap(),
        Some(next)
    );
    assert_parked_cohort(&f.independent, &agents, &lease).await;
    assert_eq!(f.observations(&parent, &agents).await.3, 1);
    f.drop_database().await;
}

async fn repeated_work_authority_abort_is_bounded_and_leaves_no_partial_publication_case(
    scoped: bool,
) {
    let f = Fixture::new().await;
    let claimed = f.claimed_authority().await;
    let (parent, agents) = active_pause_fixture(&f.independent, "repeated_abort").await;
    let before = f.observations(&parent, &agents).await;
    let start = Instant::now();
    let result = publish(&f, &claimed, &parent, scoped, 5, false).await;
    f.clear().await;
    let starts = f.starts();
    let after = f.observations(&parent, &agents).await;
    f.drop_database().await;
    assert_eq!(result, Err(SandboxStoreError::Conflict));
    assert_fresh_transactions(&starts, 5);
    assert!(start.elapsed() < Duration::from_secs(10));
    assert_eq!(after, before);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn work_authority_unknown_commit_reconciles_exact_phase_without_replaying_it() {
    let f = Fixture::new().await;
    let claimed = f.claimed_authority().await;
    let (parent, agents) = active_pause_fixture(&f.independent, "unknown_commit").await;
    let result = publish(&f, &claimed, &parent, true, 5, true).await;
    f.clear().await;
    let starts = f.starts();
    let (next, lease) = result.expect("unknown commit must retain the existing operation receipt");
    assert_fresh_transactions(&starts, 1);
    assert_eq!(
        f.independent.get_sandbox(&parent.id).await.unwrap(),
        Some(next)
    );
    assert_parked_cohort(&f.independent, &agents, &lease).await;
    assert_eq!(f.observations(&parent, &agents).await.3, 1);
    f.drop_database().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn superseded_work_authority_is_refused_without_retrying_or_publishing_children() {
    let f = Fixture::new().await;
    let claimed = f.claimed_authority().await;
    let (parent, agents) = active_pause_fixture(&f.independent, "superseded").await;
    let before = f.observations(&parent, &agents).await;
    let result = WorkAuthority::new(
        ClaimedWork::Sandbox(Box::new(claimed.clone())),
        Instant::now(),
    )
    .run(
        async {
            f.independent.sandboxes.update_one(
                doc! {"_id":claimed.id.as_str()},
                doc! {"$set":{"record.work.lease.expires_at":MINUTE,"work_lease_expires_at":MINUTE}},
            ).await.unwrap();
            let successor = f.independent.clone();
            let id = claimed.id.clone();
            tokio::spawn(async move {
                successor.claim_sandbox_work(&id, "successor", now(), work_lease_deadline()).await
            }).await.expect("successor worker must join")
                .expect("successor claim must not inherit the old authority")
                .expect("expired claim must be taken over by another worker");
            f.reset_trace();
            publish_pause_with_authority(&f, &parent).await
        },
        || async {
            f.independent.renew_sandbox_authority(&claimed, &now(), &work_lease_deadline()).await
        },
    ).await;
    assert_eq!(result, Err(SandboxStoreError::Conflict));
    assert_fresh_transactions(&f.starts(), 1);
    let successor = f
        .independent
        .get_sandbox(&claimed.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(successor.work.lease.as_ref().unwrap().holder, "successor");
    assert_eq!(f.observations(&parent, &agents).await, before);
    f.drop_database().await;
}

async fn checkpoint_publication_retries_only_aborted_authority_fence_case(scoped: bool) {
    let f = Fixture::new().await;
    let claimed = f.claimed_authority().await;
    let (parent, agents) = active_pause_fixture(&f.independent, "checkpoint_fence").await;
    let (_, mutation) = ready_offline_publication(&f.independent, &parent, &agents, &now()).await;
    let result = WorkAuthority::new(
        ClaimedWork::Sandbox(Box::new(claimed.clone())),
        Instant::now(),
    )
    .run(
        async {
            f.fail("update", 1, false).await;
            let work = f.store.publish_sandbox_checkpoint(mutation.clone());
            if scoped {
                crate::store::work_publication::scope(&f.store, work).await
            } else {
                work.await
            }
        },
        || async {
            f.independent
                .renew_sandbox_authority(&claimed, &now(), &work_lease_deadline())
                .await
        },
    )
    .await;
    f.clear().await;
    let starts = f.starts();
    let observed = f.observations(&parent, &agents).await;
    let checkpoints = f
        .independent
        .checkpoints
        .count_documents(doc! {"sandbox_id":parent.id.as_str()})
        .await
        .unwrap();
    f.drop_database().await;
    result.expect("checkpoint authority fence must retain known-aborted retry evidence");
    assert_fresh_transactions(&starts, 2);
    assert_eq!(observed.0, Some(mutation.sandbox));
    assert_eq!(observed.1, agents);
    assert_eq!(
        observed.2,
        agents
            .iter()
            .map(|agent| agent.conversation.last_seq as usize)
            .collect::<Vec<_>>()
    );
    assert_eq!(observed.3, 1);
    assert_eq!(checkpoints, 1);
}

#[path = "authority_mongo_tests_cases.rs"]
mod cases;
