use super::*;

mod receiver;
use crate::sandbox::scoped_sandbox_effects::{RetainedSandboxEffects, SandboxReceiver};
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext, Outcome};
use crate::sandbox::worker_tests::lifecycle_queue_tests::{
    b3_mongo_contracts::retained_worker, ready_agent,
};
use crate::sandbox::worker_tests::lifecycle_recovery_tests::workspace_for;
use crate::sandbox::{ManagedSandboxCredentials, SandboxCredentialCustody};
use crate::store::{MongoSandboxCredentialStore, MongoSandboxStore};
use layer2_core::sandbox::agent_io::{AgentCommandStore, AgentResponseStatus, CommandFailureCode};
use layer2_core::sandbox::binding::ProvidedCredential;
use layer2_core::sandbox::store::{AgentStore, WorkspaceStore, WorktreeStore};
use layer2_core::sandbox::{Agent, SandboxHomeRecovery, Worktree, WorktreeStatus};
use mongodb::bson::{doc, Document};
use receiver::DeadlineReceiver;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn issue_1164_revive_completes_within_budget_with_or_without_a_conversation() {
    for with_conversation in [true, false] {
        let fixture = DeadlineFixture::open(with_conversation).await;
        let ctx = fixture.context().await;
        let (receiver, worker, effects) = fixture.worker(&ctx, false).await;
        assert_eq!(
            worker
                .execute_admitted(&fixture.store, &ctx, &effects)
                .await
                .unwrap(),
            Outcome::Published,
        );
        let active = fixture
            .reader
            .get_sandbox(&ctx.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(active.status, SandboxStatus::Active);
        assert!(active.in_flight_operation().is_none());
        assert_eq!(active.lifecycle.home, fixture.parent.lifecycle.home);
        assert_eq!(
            active.runtime.as_ref().unwrap().runtime_id,
            fixture.source().runtime_id
        );
        assert_eq!(
            active.runtime.unwrap().provision_generation,
            Some(ctx.runtime_generation)
        );
        let expected = fixture
            .agent
            .iter()
            .map(|agent| {
                (
                    agent.id.to_string(),
                    agent.conversation.conversation_id.clone().unwrap(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(*receiver.calls.lock().unwrap(), [expected]);
        if let Some(agent) = &fixture.agent {
            let reopened = fixture.reader.get_agent(&agent.id).await.unwrap().unwrap();
            assert_eq!(reopened.status, AgentStatus::Ready);
            assert_eq!(reopened.worktree_id, agent.worktree_id);
            assert_eq!(
                reopened.conversation.conversation_id,
                agent.conversation.conversation_id
            );
        }
        fixture.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn issue_1164_reopen_retry_publishes_timeout_without_a_second_reopen() {
    let fixture = DeadlineFixture::open(true).await;
    let agent = fixture.agent.as_ref().unwrap();
    let command = fixture
        .store
        .reserve_retained_reopen_fixture_command(&fixture.parent, agent)
        .await;
    let phases = fixture.store.sandbox_phases("reviving");
    let rows = fixture.database.collection::<Document>("sandboxes");
    let first = fixture.context().await;
    let deadline = phases.server_time_ms().await.unwrap() + 8_000;
    assert_eq!(
        rows.update_one(
            doc! {"_id": first.sandbox_id.as_str(), "op_lease.op_id": &first.lease.op_id},
            doc! {"$set": {"op_lease.deadline_at_ms": deadline}},
        )
        .await
        .unwrap()
        .modified_count,
        1
    );
    let first = fixture.context().await;
    let (receiver, worker, effects) = fixture.worker(&first, true).await;
    assert_eq!(
        worker
            .execute_admitted(&fixture.store, &first, &effects)
            .await
            .unwrap(),
        Outcome::RetryScheduled,
    );
    assert_eq!(receiver.calls.lock().unwrap().len(), 1);
    let pending = fixture
        .reader
        .get_sandbox(&first.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pending.status, SandboxStatus::Reviving);
    assert_eq!(pending.lifecycle.home, fixture.parent.lifecycle.home);
    assert_eq!(pending.operation_lease().unwrap().deadline_at_ms, deadline);
    let until = deadline.max(pending.operation_lease().unwrap().lease_until_ms);
    let now = phases.server_time_ms().await.unwrap();
    let wait = u64::try_from(until.saturating_sub(now).max(0)).unwrap();
    tokio::time::sleep(Duration::from_millis(wait + 25)).await;

    let incumbent = fixture.context().await;
    assert_eq!(incumbent.attempt, first.attempt + 1);
    assert_eq!(incumbent.lease.deadline_at_ms, deadline);
    let Confirmed::Applied(retry) = phases
        .claim_expired_operation(
            &incumbent,
            &incumbent.lease.owner_member,
            incumbent.owner_epoch,
        )
        .await
        .unwrap()
    else {
        panic!("the worker must reclaim the expired Revive for rollback");
    };
    assert!(retry.lease.op_fence > first.lease.op_fence);
    assert_eq!(retry.lease.op_id, first.lease.op_id);
    assert_eq!(retry.lease.deadline_at_ms, deadline);
    assert_eq!(retry.keys(), first.keys());
    assert_eq!(
        worker
            .execute_admitted(&fixture.store, &retry, &effects)
            .await
            .unwrap(),
        Outcome::RolledBack,
    );
    assert_eq!(receiver.calls.lock().unwrap().len(), 1);
    assert!(receiver.fenced.load(Ordering::SeqCst));
    assert!(receiver.checked_absence.load(Ordering::SeqCst));

    let paused = fixture
        .reader
        .get_sandbox(&retry.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(paused.status, SandboxStatus::Paused);
    assert!(paused.in_flight_operation().is_none());
    assert!(paused.runtime.is_none());
    assert_eq!(paused.lifecycle.home, fixture.parent.lifecycle.home);
    let retained = paused.retained_runtime_binding().unwrap();
    assert_eq!(retained.runtime_id, fixture.source().runtime_id);
    assert_eq!(retained.runtime_version, fixture.source().runtime_version);
    assert_eq!(
        retained.provision_generation,
        Some(retry.runtime_generation)
    );
    let terminal = rows
        .find_one(doc! {"_id": retry.sandbox_id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(terminal.get_str("op_rollback_cause").unwrap(), "deadline");
    assert_eq!(
        terminal
            .get_document("op_terminal_result")
            .unwrap()
            .get_i64("op_fence")
            .unwrap(),
        i64::try_from(retry.lease.op_fence).unwrap()
    );
    let failed = fixture
        .reader
        .get_command(&command.receipt.envelope.command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(failed.receipt, command.receipt);
    assert_eq!(failed.status, AgentResponseStatus::Failed);
    assert_eq!(
        failed.work.failure.unwrap().code,
        CommandFailureCode::SandboxReviveTimeout
    );
    let parked = fixture.reader.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(parked.status, AgentStatus::Paused);
    assert_eq!(parked.conversation, agent.conversation);
    fixture.database.drop().await.unwrap();
}

struct DeadlineFixture {
    database: mongodb::Database,
    store: Arc<MongoSandboxStore>,
    reader: MongoSandboxStore,
    custody: Arc<MongoSandboxCredentialStore>,
    parent: Sandbox,
    agent: Option<Agent>,
}

impl DeadlineFixture {
    async fn open(with_conversation: bool) -> Self {
        let (client, name, store) =
            crate::store::sandbox_maintenance::mongo_integration_tests::database().await;
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
        let peer = mongodb::Client::with_uri_str(&uri).await.unwrap();
        let reader = MongoSandboxStore::open(&peer, &name).await.unwrap();
        let database = peer.database(&name);
        let custody =
            Arc::new(MongoSandboxStore::retained_revive_fixture_custody(&client, &name).await);
        let mut paused = MongoSandboxStore::retained_pause_fixture_sandbox();
        let source = paused.runtime.take().unwrap();
        paused.lifecycle.home_recovery = Some(Box::new(SandboxHomeRecovery {
            home_identity: paused
                .lifecycle
                .home
                .as_ref()
                .unwrap()
                .attachment()
                .unwrap()
                .identity()
                .unwrap(),
            source_generation: source.provision_generation.unwrap(),
            resume_pause: None,
        }));
        paused.lifecycle.suspended_runtime = Some(Box::new(source));
        paused.status = SandboxStatus::Paused;
        let key =
            ProvidedCredential::new(format!("nyx_{}", uuid::Uuid::new_v4().simple())).unwrap();
        let material = ManagedSandboxCredentials::provided_material(
            &paused.id,
            &paused.owner,
            &paused.credential.effective_reaches(),
            &key,
        )
        .unwrap();
        paused.credential.source = material.source.clone();
        paused.credential.current = Some(material.authority.clone());
        store.create_sandbox(paused.clone()).await.unwrap();
        custody.insert(material).await.unwrap();
        let agent = if with_conversation {
            let mut agent = ready_agent(&paused, SystemTime::now());
            agent.status = AgentStatus::Paused;
            agent.conversation.runtime_generation = paused
                .retained_runtime_binding()
                .unwrap()
                .provision_generation;
            let workspace = workspace_for(&agent, SystemTime::now());
            store.create_workspace(workspace.clone()).await.unwrap();
            store
                .create_worktree(Worktree {
                    id: agent.worktree_id.clone(),
                    workspace_id: agent.workspace_id.clone(),
                    sandbox_id: paused.id.clone(),
                    owner: paused.owner.clone(),
                    name: "wt-1".into(),
                    path: format!("{}/.worktrees/wt-1", workspace.path),
                    branch: "cma/wt-1".into(),
                    base_commit: "a".repeat(40),
                    status: WorktreeStatus::Ready,
                    agent_id: Some(agent.id.clone()),
                    revision: 1,
                })
                .await
                .unwrap();
            store
                .insert_retained_history_fixture(&mut agent, &layer2_core::now_rfc3339())
                .await;
            Some(agent)
        } else {
            None
        };
        let parent = store
            .admit_provided_credential_revive_fixture(&paused, &layer2_core::now_rfc3339())
            .await;
        Self {
            database,
            store: Arc::new(store),
            reader,
            custody,
            parent,
            agent,
        }
    }

    fn source(&self) -> &layer2_core::sandbox::RuntimeBinding {
        self.parent.retained_runtime_binding().unwrap()
    }

    async fn context(&self) -> OperationContext {
        let id = &self.parent.id;
        self.reader
            .read_admitted_sandbox_operation(id, layer2_core::sandbox_shard_id(id.as_str()))
            .await
            .unwrap()
            .unwrap()
    }

    async fn worker(
        &self,
        ctx: &OperationContext,
        lose_reply: bool,
    ) -> (
        Arc<DeadlineReceiver>,
        Arc<SandboxWorker>,
        RetainedSandboxEffects,
    ) {
        let receiver = Arc::new(DeadlineReceiver::new(
            &self.parent,
            self.source().provision_generation.unwrap(),
            ctx.runtime_generation,
            lose_reply,
        ));
        let worker = retained_worker(self.store.clone(), receiver.clone()).await;
        let effects = RetainedSandboxEffects {
            worker: Arc::downgrade(&worker),
            store: self.store.clone(),
            managed_credentials: None,
            credential_store: self.custody.clone(),
            receiver: SandboxReceiver(None),
        };
        (receiver, worker, effects)
    }
}
