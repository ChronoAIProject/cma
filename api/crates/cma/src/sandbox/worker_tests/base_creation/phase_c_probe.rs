//! Observe Create Phase C on the fixture's dedicated client on the disposable
//! replica set. Every command is recorded with its session, transaction
//! number and reply; failpoints are scoped to the client's app name and held
//! only around one observed invocation.
use super::super::native_pool_tests::NATIVE_POOL_FIXTURE_IMAGE;
use super::super::native_suspension_tests::FencedNativeFixture;
use super::phase_c_log::{mentions, record, sets_key, Attempt, Sent, WRITES, WRITE_CONFLICT};
use super::roster_fixtures::{observe_withheld, PinnedCreate};
use super::*;
use crate::agent_manager::shard_router::DispatchRouting;
use futures_util::TryStreamExt;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{doc, Bson, Document};
use mongodb::event::EventHandler;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

/// The fixture's own client, observed. The fixture's harness, native pools
/// and credential custody are bound to that client, so every worker runs on
/// it; invocations are told apart by windows of the command log.
pub(super) struct PhaseCProbe {
    app: String,
    log: Arc<Mutex<Vec<Sent>>>,
    admin: mongodb::Database,
}

impl PhaseCProbe {
    /// A managed fixture whose own client records every command.
    pub(super) async fn fixture() -> (FencedNativeFixture, Self) {
        let log = Arc::new(Mutex::new(Vec::new()));
        let sink = log.clone();
        let events = EventHandler::callback(move |event| record(&sink, &event));
        let fixture = FencedNativeFixture::new_managed_observed(Vec::new(), Some(events)).await;
        let probe = Self {
            app: fixture.database().name().to_owned(),
            log,
            admin: fixture.database().client().database("admin"),
        };
        (fixture, probe)
    }

    /// A worker on the fixture's client, built for one use as the fixture
    /// builds its own workers.
    pub(super) fn worker(&self, fixture: &FencedNativeFixture) -> Arc<SandboxWorker> {
        fixture.worker_for_routing(
            NATIVE_POOL_FIXTURE_IMAGE,
            "fixture-member",
            fixture.store.clone(),
            fixture.credential_custody(),
            DispatchRouting::fixture(),
        )
    }

    pub(super) fn sent(&self) -> Vec<Sent> {
        self.log.lock().unwrap().clone()
    }

    /// The log position before an observed invocation.
    pub(super) fn mark(&self) -> usize {
        self.log.lock().unwrap().len()
    }

    /// Every Create Phase C transaction: each stages the Active publication.
    pub(super) fn attempts(&self) -> Vec<Attempt> {
        self.attempts_since(0)
    }

    /// The Phase C transactions sent after `mark`.
    pub(super) fn attempts_since(&self, mark: usize) -> Vec<Attempt> {
        let mut attempts: Vec<Attempt> = Vec::new();
        for sent in self.sent().split_off(mark) {
            let (Ok(lsid), Ok(txn), Ok(false)) = (
                sent.body.get_document("lsid"),
                sent.body.get_i64("txnNumber"),
                sent.body.get_bool("autocommit"),
            ) else {
                continue;
            };
            let found = attempts
                .iter_mut()
                .find(|attempt| &attempt.lsid == lsid && attempt.txn == txn);
            match found {
                Some(attempt) => attempt.sent.push(sent.clone()),
                None => attempts.push(Attempt {
                    lsid: lsid.clone(),
                    txn,
                    sent: vec![sent.clone()],
                }),
            }
        }
        attempts.retain(|attempt| {
            let stages = |sent: &Sent| sets_key(&Bson::Document(sent.body.clone()));
            attempt.sent.iter().any(stages)
        });
        attempts
    }

    async fn fail_point(&self, mode: Bson, data: Option<Document>) {
        let mut command = doc! {"configureFailPoint": "failCommand", "mode": mode};
        if let Some(data) = data {
            command.insert("data", data);
        }
        self.admin.run_command(command).await.unwrap();
    }

    /// Mongo write conflicts on the client's next Agent writes, one for every
    /// attempt before `attempt`, each before slot 1 is admitted. Released
    /// after the one observed invocation.
    pub(super) async fn inject_write_conflicts_before(&self, attempt: i32, database: &str) {
        if attempt <= 1 {
            return;
        }
        let data = doc! {
            "failCommands": WRITES.to_vec(),
            "namespace": format!("{database}.agents"),
            "errorCode": WRITE_CONFLICT,
            "errorLabels": ["TransientTransactionError"],
            "appName": &self.app,
        };
        self.fail_point(doc! {"times": attempt - 1}.into(), Some(data))
            .await;
    }

    /// Close the connection under every abort the client sends until
    /// released. No abort is acknowledged, and the driver discards each
    /// session that lost its connection, so no later command reuses the
    /// refused transaction's session and the server keeps it open.
    pub(super) async fn drop_abort_replies(&self) {
        let data = doc! {
            "failCommands": ["abortTransaction"],
            "closeConnection": true,
            "appName": &self.app,
        };
        self.fail_point("alwaysOn".into(), Some(data)).await;
    }

    /// Keep an abandoned transaction open for `seconds`; returns the
    /// previous limit so the test can restore it.
    pub(super) async fn extend_transaction_lifetime(&self, seconds: i32) -> i32 {
        let set = doc! {"setParameter": 1, "transactionLifetimeLimitSeconds": seconds};
        let reply = self.admin.run_command(set).await.unwrap();
        match reply.get("was") {
            Some(Bson::Int32(was)) => *was,
            Some(Bson::Int64(was)) => i32::try_from(*was).unwrap(),
            other => panic!("unexpected previous limit: {other:?}"),
        }
    }

    pub(super) async fn release_fail_point(&self) {
        self.fail_point("off".into(), None).await;
    }

    /// A worker reaches Phase C and slot 1 is refused with a confirmed abort:
    /// the ordinary control before the observed invocation.
    pub(super) async fn confirmed_refusal_control(
        &self,
        fixture: &FencedNativeFixture,
        create: &PinnedCreate,
    ) {
        let bound = SystemTime::now() + Duration::from_secs(60);
        let worker = self.worker(fixture);
        let mark = self.mark();
        loop {
            observe_withheld(fixture, create).await;
            let result = worker.run_one(&create.sandbox.id, SystemTime::now()).await;
            if matches!(result, Err(SandboxStoreError::AgentCreationConflict)) {
                break;
            }
            let recent = || {
                let sent = self.sent();
                let tail = sent.iter().rev().take(15).rev();
                let brief = |sent: &Sent| (sent.name.clone(), sent.target().map(str::to_owned));
                tail.map(|sent| {
                    (
                        brief(sent),
                        sent.reply.clone().map(|reply| reply.map(|_| ())),
                    )
                })
                .collect::<Vec<_>>()
            };
            assert!(
                SystemTime::now() < bound,
                "Phase C never ran: {result:?}; recent commands: {:?}",
                recent()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let attempts = self.attempts_since(mark);
        let refused = attempts.last().unwrap();
        assert!(refused.slot_zero_staged(create), "{refused:?}");
        assert!(refused.refused_slot_one(create), "{refused:?}");
        assert!(refused.abort_confirmed() && !refused.commit_sent());
    }

    /// The exact open transaction, if the server still holds it.
    pub(super) async fn transaction_state(&self, original: &Attempt) -> Option<Document> {
        let filter = doc! {
            "lsid.id": original.lsid.get("id").unwrap().clone(),
            "transaction.parameters.txnNumber": original.txn,
        };
        let pipeline = [
            doc! {"$currentOp": {"idleSessions": true, "allUsers": true}},
            doc! {"$match": filter},
        ];
        let cursor = self.admin.aggregate(pipeline).await.unwrap();
        let rows: Vec<Document> = cursor.try_collect().await.unwrap();
        rows.into_iter().next()
    }

    pub(super) async fn assert_transaction_outstanding(&self, original: &Attempt) {
        let state = self.transaction_state(original).await;
        let state = state.expect("the refused transaction is still open");
        assert_eq!(state.get_str("type").ok(), Some("idleSession"), "{state:?}");
        assert!(state.contains_key("transaction"), "{state:?}");
    }

    /// End the exact fixture session and wait until its transaction is gone.
    pub(super) async fn kill_exact_session(&self, original: &Attempt) {
        let kill = doc! {"killSessions": [original.lsid.clone()]};
        self.admin.run_command(kill).await.unwrap();
        let bound = SystemTime::now() + Duration::from_secs(10);
        while self.transaction_state(original).await.is_some() {
            assert!(
                SystemTime::now() < bound,
                "the transaction outlived its kill"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// One scoped sweep on a fresh worker once the Create's retry is
    /// due under the server clock, inside the original deadline. It must
    /// discover this Sandbox with a read and then, in a distinct later
    /// command, attempt to claim it with a parent write.
    pub(super) async fn run_eligible_scoped_sweep(
        &self,
        fixture: &FencedNativeFixture,
        create: &PinnedCreate,
    ) -> Sweep {
        let id = create.sandbox.id.as_str();
        let rows = fixture.database().collection::<Document>("sandboxes");
        let phases = fixture.store.sandbox_phases("provisioning");
        let bound = SystemTime::now() + Duration::from_secs(30);
        loop {
            let server = phases.server_time_ms().await.unwrap();
            assert!(server < create.operation.deadline_at_ms, "deadline passed");
            let row = rows.find_one(doc! {"_id": id}).await.unwrap().unwrap();
            if let Ok(due) = row.get_i64("op_retry_at_ms") {
                if due > server {
                    let wait = u64::try_from(due - server).unwrap() + 50;
                    tokio::time::sleep(Duration::from_millis(wait)).await;
                    continue;
                }
            }
            let before = self.mark();
            let routing = DispatchRouting::fixture();
            let worker = self.worker(fixture);
            let sweep = worker.run_due_in(SystemTime::now(), &routing);
            let outcome = tokio::time::timeout(Duration::from_secs(8), sweep).await;
            let sent = self.sent().split_off(before);
            let discovery = sent.iter().find(|sent| {
                !sent.is_write()
                    && matches!(&sent.reply, Some(Ok(reply))
                        if mentions(&Bson::Document(reply.clone()), id))
            });
            let claim = discovery.and_then(|discovery| {
                sent.iter().find(|sent| {
                    sent.request != discovery.request
                        && sent.at_ms >= discovery.at_ms
                        && sent.is_write()
                        && sent.target() == Some("sandboxes")
                        && mentions(&Bson::Document(sent.body.clone()), id)
                })
            });
            if let (Some(discovery), Some(claim)) = (discovery, claim) {
                return Sweep {
                    outcome: format!("{outcome:?}"),
                    discovery: (discovery.request, discovery.name.clone()),
                    claim: (claim.request, claim.name.clone(), claim.reply.is_some()),
                    attempts: self.attempts_since(before),
                };
            }
            assert!(SystemTime::now() < bound, "no claim attempt: {sent:?}");
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    /// No Phase C transaction has committed.
    pub(super) fn assert_no_create_commit(&self) {
        for attempt in self.attempts() {
            assert!(!attempt.commit_sent(), "{attempt:?}");
        }
    }

    /// Sweep until the Create commits, asserting the
    /// original operation and deadline on every observation before it.
    pub(super) async fn run_recovery_sweeps(
        &self,
        fixture: &FencedNativeFixture,
        create: &PinnedCreate,
    ) -> Attempt {
        let bound = SystemTime::now() + Duration::from_secs(60);
        while fixture.stored(&create.sandbox.id).await.status != SandboxStatus::Active {
            observe_withheld(fixture, create).await;
            assert!(SystemTime::now() < bound, "the Create never recovered");
            let swept = self.run_eligible_scoped_sweep(fixture, create).await;
            eprintln!("recovery sweep: {swept:?}");
        }
        let committed = self
            .attempts()
            .into_iter()
            .filter(Attempt::commit_sent)
            .collect::<Vec<_>>();
        let [commit] = committed.as_slice() else {
            panic!("exactly one Create publication commits: {committed:?}");
        };
        commit.clone()
    }
}

/// One eligible scoped sweep: its outcome, its distinct discovery read and
/// claim write, and the Phase C transactions it ran itself.
#[derive(Debug)]
pub(super) struct Sweep {
    pub(super) outcome: String,
    pub(super) discovery: (i32, String),
    /// The claim's request id, command name and whether any reply arrived.
    pub(super) claim: (i32, String, bool),
    pub(super) attempts: Vec<Attempt>,
}
