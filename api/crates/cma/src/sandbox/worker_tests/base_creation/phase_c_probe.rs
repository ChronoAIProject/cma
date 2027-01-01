//! Observe Create Phase C on the fixture's dedicated client on the disposable
//! replica set. Every command is recorded with its session, transaction
//! number and reply; failpoints are scoped to the client's app name and held
//! only around one observed invocation.
use super::super::native_pool_tests::NATIVE_POOL_FIXTURE_IMAGE;
use super::super::native_suspension_tests::FencedNativeFixture;
use super::phase_c_log::{
    mentions, one_row, record, sets_key, Attempt, Operation, Sent, WRITES, WRITE_CONFLICT,
};
use super::public_pause::assert_public_pause_refused;
use super::roster_fixtures::{assert_nothing_published, observe_withheld, PinnedCreate};
use super::*;
use crate::agent_manager::shard_router::{DispatchFixture, DispatchRouting};
use futures_util::TryStreamExt;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{doc, Bson, Document};
use mongodb::event::EventHandler;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

#[path = "held_window.rs"]
mod held_window;
use held_window::{Sweep, Window};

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
        self.close_connections_under("abortTransaction").await;
    }

    async fn close_connections_under(&self, command: &str) {
        let data = doc! {"failCommands": [command], "closeConnection": true, "appName": &self.app};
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

    /// Close the connection under every session kill the client sends until
    /// released: the held session cannot be ended through the client.
    pub(super) async fn refuse_session_kills(&self) {
        self.close_connections_under("killSessions").await;
    }

    /// The parent's majority-committed record of the Phase C attempt that
    /// may still hold it, if any.
    pub(super) async fn recorded_session(
        &self,
        fixture: &FencedNativeFixture,
        create: &PinnedCreate,
    ) -> Option<Document> {
        let rows = fixture.database().collection::<Document>("sandboxes");
        let row = rows
            .find_one(doc! {"_id": create.sandbox.id.as_str()})
            .read_concern(mongodb::options::ReadConcern::majority())
            .await
            .unwrap()
            .unwrap();
        row.get_document("op_create_publication_session")
            .ok()
            .cloned()
    }

    /// The parent names the original attempt's session under the original
    /// operation, fence and deadline.
    pub(super) async fn assert_session_recorded(
        &self,
        fixture: &FencedNativeFixture,
        create: &PinnedCreate,
        original: &Attempt,
    ) {
        let recorded = self.recorded_session(fixture, create).await;
        let recorded = recorded.expect("the held attempt stays recorded");
        let op = &create.operation;
        assert_eq!(recorded.get_document("lsid").ok(), Some(&original.lsid));
        assert_eq!(recorded.get_str("op_id").ok(), Some(op.op_id.as_str()));
        let fence = i64::try_from(op.op_fence).unwrap();
        assert_eq!(
            recorded.get_i64("op_fence").ok(),
            Some(fence),
            "{recorded:?}"
        );
        assert_eq!(
            recorded.get_i64("deadline_at_ms").ok(),
            Some(op.deadline_at_ms)
        );
    }

    /// An eligible sweep in which the worker executed the claimed Create.
    /// Receiver custody may decline a confirmed claim inside its own lease
    /// window; such a sweep runs nothing (`Ok(0)`), so it is recorded, held
    /// to the same zero-transaction and zero-roster bounds, and repeated
    /// inside the original deadline.
    pub(super) async fn run_executing_sweep(
        &self,
        fixture: &FencedNativeFixture,
        create: &PinnedCreate,
    ) -> Sweep {
        loop {
            let swept = self.run_eligible_scoped_sweep(fixture, create).await;
            if swept.outcome != "Ok(Ok(0))" || !swept.kills.is_empty() {
                return swept;
            }
            swept.window.assert_quiet(&swept);
            eprintln!("custody declined the claimed sweep: {}", swept.brief());
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    /// A sweep while the original transaction is held: it discovered and
    /// claimed the original operation, then started no transaction of its
    /// own, touched no roster row and committed nothing; the original
    /// transaction and its session record remain, and nothing is public.
    pub(super) async fn assert_withheld_sweep(
        &self,
        fixture: &FencedNativeFixture,
        create: &PinnedCreate,
        original: &Attempt,
        swept: &Sweep,
    ) {
        assert_ne!(swept.discovery.0, swept.claim.0, "{swept:?}");
        assert_eq!(swept.claim.2, "confirmed live incumbent", "{swept:?}");
        // The sweep asked to end exactly the held session and was refused.
        let held = doc! {"killSessions": [original.lsid.clone()]};
        assert!(
            !swept.kills.is_empty(),
            "no kill of the held session: {swept:?}"
        );
        for (kill, ended) in &swept.kills {
            assert_eq!(kill.get("killSessions"), held.get("killSessions"));
            assert!(!ended, "{swept:?}");
        }
        assert!(
            swept.transactions.is_empty(),
            "fresh transaction: {swept:?}"
        );
        assert!(swept.attempts.is_empty(), "fresh Phase C: {swept:?}");
        assert_eq!(swept.roster, 0, "{swept:?}");
        // So did every earlier sweep of this result, claim or not.
        swept.window.assert_quiet(swept);
        self.assert_transaction_outstanding(original).await;
        self.assert_session_recorded(fixture, create, original)
            .await;
        self.assert_no_create_commit();
        observe_withheld(fixture, create).await;
        assert_nothing_published(fixture, create, None).await;
        assert_public_pause_refused(fixture, &create.sandbox.id).await;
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
        let (lsid, txn) = (&original.lsid, original.txn);
        let open = self.transaction_state(original).await.is_some();
        eprintln!("held lsid {lsid:?} txnNumber {txn} open before its kill: {open}");
        let kill = doc! {"killSessions": [original.lsid.clone()]};
        self.admin.run_command(kill).await.unwrap();
        let (killed, bound) = (Instant::now(), Duration::from_secs(10));
        while self.transaction_state(original).await.is_some() {
            assert!(
                killed.elapsed() < bound,
                "the transaction outlived its kill"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let ms = killed.elapsed().as_millis();
        eprintln!("held lsid {lsid:?} txnNumber {txn} absent {ms} ms after its kill");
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
        let (start, mut sweeps) = (self.mark(), 0);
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
            sweeps += 1;
            let sent = self.sent().split_off(before);
            let discovery = sent.iter().find(|sent| {
                !sent.is_write()
                    && matches!(&sent.reply, Some(Ok(reply))
                        if mentions(&Bson::Document(reply.clone()), id))
            });
            // The live incumbent's guarded confirmation read or the
            // expired-lease claim, each of the original operation and fence.
            let op = Operation {
                sandbox: id,
                op_id: &create.operation.op_id,
                fence: i64::try_from(create.operation.op_fence).unwrap(),
                deadline: create.operation.deadline_at_ms,
            };
            let claim = discovery.and_then(|discovery| {
                sent.iter().find(|sent| {
                    sent.request != discovery.request
                        && sent.at_ms >= discovery.at_ms
                        && (op.confirms(sent) || op.claims_expired(sent))
                })
            });
            if let (Some(discovery), Some(claim)) = (discovery, claim) {
                let own = claim.transaction();
                let committed = |own: &(Document, i64)| {
                    sent.iter().any(|sent| {
                        sent.name == "commitTransaction"
                            && sent.transaction().as_ref() == Some(own)
                            && sent.succeeded()
                    })
                };
                let disposition = match &own {
                    None if one_row(claim) => "confirmed live incumbent".to_owned(),
                    Some(own) if one_row(claim) && committed(own) => {
                        "claimed expired lease".to_owned()
                    }
                    _ => format!("failed {:?}", claim.reply),
                };
                let kills = sent
                    .iter()
                    .filter(|sent| sent.name == "killSessions")
                    .map(|sent| (sent.body.clone(), sent.succeeded()))
                    .collect();
                let mut transactions: Vec<(Document, i64)> = sent
                    .iter()
                    .filter(|sent| sent.starts_transaction())
                    .filter_map(Sent::transaction)
                    .filter(|started| Some(started) != own.as_ref())
                    .collect();
                transactions.dedup();
                return Sweep {
                    outcome: format!("{outcome:?}"),
                    discovery: (discovery.request, discovery.name.clone()),
                    claim: (claim.request, claim.name.clone(), disposition),
                    kills,
                    transactions,
                    roster: sent.iter().filter(|sent| sent.touches_roster()).count(),
                    commands: sent.len(),
                    attempts: self.attempts_since(before),
                    window: Window::of(
                        &self.sent()[start..],
                        &op,
                        sweeps,
                        self.attempts_since(start).len(),
                    ),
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
            eprintln!("recovery sweep: {}", swept.brief());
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
