//! Count complete-log Mongo reads through the fenced Agent control writer.
use super::*;
use crate::agent_manager::shard_router::{DispatchFixture, DispatchRouting};
use crate::sandbox::agent_worker::ScheduleOutcome;
use crate::sandbox::agent_worker_tests::cleanup_scheduling_tests::{
    admit_delete, ScopedDeleteFixture,
};
use crate::sandbox::agent_worker_tests::ledger_hold_tests::{self as hold, ReceiverEffect};
use cma_am_mongo_primitives::guarded::TransitionOutcome;
use layer2_core::agent_ownership::{AgentPlacementTarget, Authority};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{AgentStopRequest, SandboxStoreError};
use mongodb::{
    event::{cmap::CmapEvent, command::CommandEvent, EventHandler},
    options::ClientOptions,
};

mod races;
mod transactions;
mod work_retry_policy_tests;

#[derive(Clone)]
pub(super) struct Claim {
    pub(super) agent: Agent,
    pub(super) lease: ActiveOpLease,
    pub(super) authority: Arc<Authority>,
    pub(super) tail: AgentLogEntry,
}

pub(super) struct Fixture {
    pub(super) client: Client,
    pub(super) name: String,
    pub(super) scope: ScopedDeleteFixture,
    scans: Arc<AtomicUsize>,
    app: String,
}

impl Fixture {
    pub(super) async fn new() -> Self {
        Self::with_checkouts(None).await
    }

    pub(super) async fn with_checkouts(checkouts: Option<Arc<AtomicUsize>>) -> Self {
        let app = format!("cma-control-retry-{}", uuid::Uuid::new_v4().simple());
        let scans = Arc::new(AtomicUsize::new(0));
        let observed = scans.clone();
        let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
            .await
            .unwrap();
        options.app_name = Some(app.clone());
        if let Some(checkouts) = checkouts {
            options.cmap_event_handler = Some(EventHandler::callback(move |event| {
                if matches!(event, CmapEvent::ConnectionCheckedOut(_)) {
                    checkouts.fetch_add(1, Ordering::SeqCst);
                }
            }));
        }
        options.command_event_handler = Some(EventHandler::callback(move |event| {
            if let CommandEvent::Started(event) = event {
                if event.command_name == "find"
                    && event.command.get_str("find").ok() == Some("agent_log")
                    && event
                        .command
                        .get_document("filter")
                        .is_ok_and(|filter| filter.len() == 1 && filter.contains_key("agent_id"))
                    && event.command.contains_key("sort")
                    && event.command.contains_key("limit")
                {
                    observed.fetch_add(1, Ordering::SeqCst);
                }
            }
        }));
        let client = Client::with_options(options).unwrap();
        let scope = ScopedDeleteFixture::with_client(client.clone(), None).await;
        let name = scope.database.name().to_owned();
        Self {
            client,
            name,
            scope,
            scans,
            app,
        }
    }

    fn reset_scans(&self) {
        self.scans.store(0, Ordering::SeqCst);
    }

    fn scans(&self) -> usize {
        self.scans.load(Ordering::SeqCst)
    }

    pub(super) async fn pending(&self, kind: MajorOpKind) -> Agent {
        let agent = match kind {
            MajorOpKind::StopAgent => pending_stop(&self.scope, "numbered-retry-stop").await,
            MajorOpKind::DeleteAgent => admit_delete(&self.scope, "numbered-retry-delete").await,
            _ => panic!("fixture requires an admitted Agent control"),
        };
        fill_history(&self.client, &self.name, &self.scope.harness, &agent.id).await
    }

    pub(super) async fn claim(&self, id: &AgentId) -> Claim {
        let candidate = self.scope.candidate(id).await;
        let routing = DispatchRouting::fixture();
        let placement = routing.snapshot(tokio::time::Instant::now()).unwrap();
        let scope = placement.work_scope().unwrap();
        let authority = self
            .scope
            .coordinator
            .acquire_target(&AgentPlacementTarget {
                agent_id: candidate.id.clone(),
                sandbox_id: candidate.sandbox_id.clone(),
            })
            .await
            .unwrap()
            .unwrap();
        let store = &self.scope.harness.store;
        let (agent, _, _, _, lease, _, _) = authority
            .run(store.claim_scoped_agent_control(&scope, &candidate, SystemTime::now()))
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let tail = store
            .agent_log_entry(id, agent.conversation.last_seq)
            .await
            .unwrap()
            .unwrap();
        Claim {
            agent,
            lease,
            authority,
            tail,
        }
    }

    pub(super) async fn retry(
        &self,
        store: &MongoSandboxStore,
        claim: &Claim,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        self.retry_after(store, claim, Duration::from_secs(30))
            .await
    }

    async fn retry_after(
        &self,
        store: &MongoSandboxStore,
        claim: &Claim,
        delay: Duration,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        claim
            .authority
            .run(store.retry_scoped_agent_control(
                &claim.agent,
                &claim.lease,
                Some(&claim.tail),
                "agent_cleanup_receiver_unavailable",
                delay,
            ))
            .await
            .unwrap()
    }

    async fn marked_claim(&self) -> Claim {
        let initial = self.pending(MajorOpKind::StopAgent).await;
        let first = self.claim(&initial.id).await;
        assert_eq!(
            self.retry(&self.scope.harness.store, &first).await.unwrap(),
            TransitionOutcome::Applied
        );
        make_retry_due(&self.scope, &initial.id).await;
        self.claim(&initial.id).await
    }

    pub(super) async fn cleanup(self) {
        self.scope.database.drop().await.unwrap();
    }
}

pub(super) async fn pending_stop(scope: &ScopedDeleteFixture, key: &str) -> Agent {
    let h = &scope.harness;
    let admitted = h.admit(key, vec![]).await;
    let candidate = scope.candidate(&admitted.id).await;
    assert_eq!(scope.run(&candidate).await, ScheduleOutcome::Completed);
    let ready = h.stored(&admitted.id).await;
    h.store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&ready),
            reason: AgentStopReason::Owner,
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap()
        .into_agent()
}

// Move the fixture clock past the due time and custody expiry without sleeping.
pub(super) async fn make_retry_due(scope: &ScopedDeleteFixture, id: &AgentId) {
    let row = scope.row(id).await;
    let now = layer2_core::now_rfc3339();
    assert_eq!(
        scope
            .database
            .collection::<Document>("agents")
            .update_one(
                doc! {"_id": id.as_str(), "revision": row.get_i64("revision").unwrap()},
                doc! {"$set": {"work_ready_at": &now,
                "record.work.ready_at": &now, "op_lease.lease_until_ms": 1_i64}},
            )
            .await
            .unwrap()
            .matched_count,
        1,
    );
}

fn assert_retry(current: &Agent, saved: &Agent, delay: u64) {
    assert_eq!(saved.status, current.status);
    assert_eq!(saved.revision, current.revision + 1);
    assert_eq!(saved.work.attempts, current.work.attempts + 1);
    assert_eq!(saved.work.original_open, current.work.original_open);
    assert_eq!(saved.work.cleanup_debt, current.work.cleanup_debt);
    assert_capacity_retry(current, saved);
    assert_eq!(
        layer2_core::seconds_from_rfc3339(&saved.work.ready_at).unwrap()
            - layer2_core::seconds_from_rfc3339(&saved.updated_at).unwrap(),
        delay,
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn marked_failed_cleanup_keeps_the_selected_retry_to_one_history_scan() {
    for kind in [MajorOpKind::StopAgent, MajorOpKind::DeleteAgent] {
        let f = Fixture::new().await;
        let initial = f.pending(kind).await;
        for delay in [30, 60, 120] {
            let current = f.claim(&initial.id).await;
            assert_eq!(current.lease.op_kind, kind);
            f.reset_scans();
            assert_eq!(
                f.retry(&f.scope.harness.store, &current).await.unwrap(),
                TransitionOutcome::Applied
            );
            assert_eq!(f.scans(), 1, "{kind:?}");
            let saved = f.scope.harness.stored(&initial.id).await;
            assert_retry(&current.agent, &saved, delay);
            assert_capacity_marker(&f.scope.harness.store, &saved).await;
            let row = f.scope.row(&initial.id).await;
            let retry = row.get_document("agent_control_retry").unwrap();
            assert_eq!(retry.get_str("operation_id").unwrap(), current.lease.op_id);
            assert_eq!(
                retry.get_i64("tail_seq").unwrap(),
                current.agent.conversation.last_seq as i64
            );
            assert_eq!(
                retry.get_i64("published_tail_seq").unwrap(),
                saved.conversation.last_seq as i64
            );
            make_retry_due(&f.scope, &initial.id).await;
        }
        let candidate = f.scope.candidate(&initial.id).await;
        assert_eq!(f.scope.run(&candidate).await, ScheduleOutcome::Completed);
        let completed = f.scope.harness.stored(&initial.id).await;
        assert!(completed.work.is_settled());
        assert!(completed.conversation.last_seq > initial.conversation.last_seq + 1);
        f.cleanup().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn real_failed_close_runs_the_selected_retry_without_repeating_diagnostics() {
    let (scope, receiver) = hold::scoped_receiver().await;
    let initial = pending_stop(&scope, "full-history-stop-receiver-retry").await;
    let client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let initial = fill_history(&client, scope.database.name(), &scope.harness, &initial.id).await;
    let original = scope.lease(&initial.id).await;
    let candidate = scope.candidate(&initial.id).await;
    for attempt in 1..=70 {
        scope.coordinator.maintain().await.unwrap();
        receiver.refuse(
            ReceiverEffect::Stop,
            AdapterError::Unavailable("fixture unavailable".into()),
        );
        scope.run(&candidate).await;
        let saved = scope.harness.stored(&initial.id).await;
        assert_eq!(saved.work.attempts, attempt);
        assert_eq!(saved.status, AgentStatus::Stopping);
        assert_capacity_retry(&initial, &saved);
        assert_capacity_marker(&scope.harness.store, &saved).await;
        assert_eq!(scope.lease(&initial.id).await.op_id, original.op_id);
        make_retry_due(&scope, &initial.id).await;
    }
    assert_eq!(scope.run(&candidate).await, ScheduleOutcome::Completed);
    assert_eq!(
        scope.harness.stored(&initial.id).await.status,
        AgentStatus::Stopped
    );
    assert_eq!(receiver.count(ReceiverEffect::Stop), 71);
    scope.database.drop().await.unwrap();
}
