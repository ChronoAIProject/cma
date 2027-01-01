//! The record of the Open of a restarting Agent, with real rows, leases, digests and transactions.
use super::{
    checkpoint_receipt::capturing,
    history_log::HistoryLog,
    mongo_peer::{found, Peer},
    owner_stop::{fence_effect, inserted, missed, refused, update, Own, LINEAGE},
    publication_history::stored,
    restart_ready,
    restart_work::restart_row,
};
use cma_core_store::{
    agent_control_lineage::snapshot::LineageReaders,
    agent_control_transaction::restart_dispatch::{rules::*, *},
    agent_log_segments::{digest::incarnation, transaction_scope::TransactionScope, FORMAT},
    agent_log_storage::INTEGRITY_FIELD,
    agent_restart_dispatch::live_restart_expression,
    agent_restart_work::DISPATCH_FIELD,
    agent_worker_capacity::rules::CapacityEffect,
    sandbox_storage::agent_records::{agent_document, agent_replacement_fields},
    DOCUMENT_SCHEMA_VERSION,
};
use cma_kit_mongo::{record_bson, transactions::CommitResolution};
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
    store::{AgentRestartDispatch, AgentRestartWork, SandboxStoreError},
    Agent, AgentCleanupDebt, AgentEffect, AgentWorkReceipt, Sandbox, SandboxStatus,
    WorkspaceStatus, Worktree, WorktreeStatus,
};
use layer3_adapter::{AgentOpenRequest, AgentProcessAction, AgentSlot, RuntimeOptions};
use mongodb::{
    bson::{deserialize_from_document, doc, Bson, Document, Timestamp},
    error::{TRANSIENT_TRANSACTION_ERROR, UNKNOWN_TRANSACTION_COMMIT_RESULT},
};
use std::sync::atomic::{AtomicUsize, Ordering};

const AT: &str = "2026-12-31T00:01:00Z";
const AT_MS: i64 = 1_798_675_260_000;
const LATER: &str = "2026-12-31T00:01:01Z";
const CONVERSATION: &str = "kept-conversation";
/// The time of every answer.
const TIME: Timestamp = Timestamp {
    time: 9,
    increment: 1,
};
/// Every write of a new record, and its commit.
const WRITES: [&str; 6] = [
    "update agents",
    "insert fences",
    "update worktrees",
    "update workspaces",
    "update sandboxes",
    "commitTransaction",
];
const ABORTED: &str = "abortTransaction";

/// A stored Sandbox keeps its operation beside its record.
const READERS: LineageReaders = LineageReaders {
    sandbox: |row| {
        let mut sandbox = (LINEAGE.sandbox)(row)?;
        let lease = row.get_document("op_lease").ok();
        let lease = lease.map(|lease| deserialize_from_document(lease.clone()).unwrap());
        sandbox.hydrate_operation_lease(lease);
        Ok(sandbox)
    },
    ..LINEAGE
};

const STEPS: DispatchSteps<HistoryLog> = DispatchSteps {
    readers: READERS,
    runtime_options: options,
    fence_effect,
};

/// Options that name the Agent, its Sandbox and its Worktree.
fn options(agent: &Agent, sandbox: &Sandbox, worktree: &Worktree) -> RuntimeOptions {
    RuntimeOptions {
        slot: AgentSlot::new(agent.id.as_str()),
        working_directory: worktree.path.clone(),
        home_directory: format!("/home/{}", sandbox.id),
        ..RuntimeOptions::default()
    }
}

fn receipt(effect: AgentEffect) -> AgentWorkReceipt {
    AgentWorkReceipt {
        effect,
        operation_id: "earlier".into(),
        request_sha256: "0".repeat(64),
        completed_at: "2026-01-01T00:00:30Z".into(),
    }
}

/// A restarting Agent on the parents that it left, and the Open that its worker wants to record.
#[derive(Clone)]
struct Case {
    base: restart_ready::Fixture,
    request: AgentRestartDispatch,
}

fn case() -> Case {
    let mut base = restart_ready::fixture();
    base.lease.lease_until_ms = AT_MS + 5_000;
    base.lease.deadline_at_ms = AT_MS + 60_000;
    base.agent.work.cleanup_debt.clear();
    base.agent.work.receipts = vec![
        receipt(AgentEffect::OpenConversation),
        receipt(AgentEffect::AddWorktree),
        receipt(AgentEffect::CloseProcess),
    ];
    let open = AgentOpenRequest::new(
        AgentProcessAction::Open.operation_id(base.agent.id.as_str(), 4),
        options(&base.agent, &base.sandbox, &base.worktree),
        Some(CONVERSATION.into()),
    );
    let request = AgentRestartDispatch {
        claimed: base.agent.clone(),
        work: AgentRestartWork {
            acceptance: base.accepted.clone(),
            lease: base.lease.clone(),
            dispatched_open: None,
        },
        open,
        dispatched_at: AT.into(),
    };
    let case = Case { base, request }.claimed();
    assert!(case.base.sandbox.operation_lease().is_none());
    let qualified = case.base.agent.validate_prerequisites(&case.base.worktree);
    qualified.expect("the Agent may open in its Worktree");
    case
}

impl Case {
    /// The worker claimed exactly this Agent with this Restart.
    fn claimed(mut self) -> Self {
        let lease = self.base.lease.clone();
        self.base.agent.hydrate_operation_lease(Some(lease.clone()));
        self.request.claimed = self.base.agent.clone();
        self.request.work.lease = lease;
        self.request.work.acceptance = self.base.accepted.clone();
        self
    }

    fn with(&self, change: fn(&mut Self)) -> Self {
        let mut other = self.clone();
        change(&mut other);
        other.claimed()
    }

    /// The same Restart after this Open was recorded.
    fn recorded(&self, open: &AgentOpenRequest) -> Self {
        let mut other = self.clone();
        let work = &mut other.base.agent.work;
        work.receipts = vec![receipt(AgentEffect::AddWorktree)];
        work.cleanup_debt = vec![debt(open)];
        other.request.work.dispatched_open = Some(open.clone());
        other.claimed()
    }

    /// The Agent as a new record writes it.
    fn next(&self) -> Agent {
        let mut agent = self.base.agent.clone();
        agent.revision = 12;
        agent.updated_at = AT.into();
        agent.work.receipts = vec![receipt(AgentEffect::AddWorktree)];
        agent.work.cleanup_debt = vec![debt(&self.request.open)];
        agent
    }

    /// The row of the Agent beside its Restart, its recorded Open and the proof of its log.
    fn row(&self) -> Document {
        let mut row = agent_document(&self.base.agent).unwrap();
        row.extend(stored(&self.base.agent, &self.base.history()));
        row.extend(restart_row(&self.base.lease, &self.base.accepted));
        if let Some(open) = &self.request.work.dispatched_open {
            row.insert(DISPATCH_FIELD, record_bson(open).unwrap());
        }
        row
    }

    fn lineage(&self) -> [Document; 4] {
        let mut rows = self.base.lineage_of(self.row());
        if let Some(lease) = self.base.sandbox.operation_lease() {
            rows[3].insert("op_lease", record_bson(lease).unwrap());
        }
        rows
    }
}

fn debt(open: &AgentOpenRequest) -> AgentCleanupDebt {
    AgentCleanupDebt::open(open.operation_id.clone(), open.request_sha256.clone())
}

fn step(command: &Document) -> String {
    let (name, rows) = command.iter().next().unwrap();
    match rows.as_str() {
        Some(rows) => format!("{name} {rows}"),
        None => name.clone(),
    }
}

/// Every write and the end of the transaction, in the order of sending.
fn writes(sent: &[Document]) -> Vec<String> {
    let names = sent.iter().map(step);
    names
        .filter(|name| {
            name.starts_with("insert")
                || name.starts_with("update")
                || name.ends_with("Transaction")
        })
        .collect()
}

fn done() -> Document {
    doc! {"ok": 1}
}

fn labelled(label: &str, text: &str) -> Document {
    let mut reply = refused(text);
    reply.insert("errorLabels", vec![label]);
    reply
}

fn transient() -> Document {
    labelled(TRANSIENT_TRANSACTION_ERROR, "run it again")
}

fn unknown() -> Document {
    labelled(UNKNOWN_TRANSACTION_COMMIT_RESULT, "no answer")
}

fn nothing(rows: &str) -> Document {
    let namespace = format!("peer_fixture.{rows}");
    doc! {"ok": 1, "cursor": {"id": 0_i64, "ns": namespace, "firstBatch": []}}
}

type Ended = Result<DispatchAttempt, SandboxStoreError>;

/// Run one transaction of this request on these rows, and name every command.
async fn run_on(
    request: &AgentRestartDispatch,
    lineage: [Document; 4],
    own: Own,
    (commit, time): (Document, Option<Timestamp>),
) -> (Ended, Vec<Document>) {
    let seen = AtomicUsize::new(0);
    let peer = Peer::start(move |command| {
        let name = step(command);
        let answer = |index: usize| found(command, vec![lineage[index].clone()]);
        let mut reply = match name.as_str() {
            "find agents" => answer(0)?,
            "find worktrees" => answer(1)?,
            "find workspaces" => answer(2)?,
            "find sandboxes" => answer(3)?,
            "commitTransaction" => commit.clone(),
            _ if name.starts_with("find") => found(command, vec![])?,
            _ => doc! {"ok": 1, "n": 1, "nModified": 1},
        };
        if let Some((own, before, answer)) = &own {
            if *own == name && seen.fetch_add(1, Ordering::SeqCst) == *before {
                reply = answer.clone();
            }
        }
        if let Some(time) = time {
            reply.insert("operationTime", time);
        }
        Some(reply)
    })
    .await;
    let (log, core) = (HistoryLog::new(&peer, Ok(vec![])), peer.store());
    let mut session = peer.client.start_session().await.unwrap();
    let ended = attempt((log.logs(), &core), &STEPS, request, &mut session).await;
    (ended, peer.sent())
}

async fn run(case: &Case, own: Own, commit: Document) -> (Ended, Vec<Document>) {
    run_on(&case.request, case.lineage(), own, (commit, Some(TIME))).await
}

fn recorded(ended: Ended) -> Agent {
    match ended {
        Ok(DispatchAttempt::Recorded(agent)) => *agent,
        Ok(_) => panic!("the record has no answer"),
        Err(error) => panic!("the Open is not recorded: {error}"),
    }
}

fn error(ended: Ended) -> SandboxStoreError {
    match ended {
        Err(error) => error,
        Ok(_) => panic!("the Open is not refused"),
    }
}

/// The parents take the marker of this dispatch after the owner of the Agent was held.
fn held(case: &Case, sent: &[Document]) {
    let named = |name: &str| sent.iter().find(|command| step(command) == name).unwrap();
    let fence = inserted(named("insert fences"));
    assert_eq!(fence.get_str("_id").unwrap(), "agt_fixture");
    let keys = case.base.lease.effect_keys("agt_fixture");
    let marker = Bson::from(keys.supervisor_operation_key("restart_dispatch").as_str());
    for name in &WRITES[2..5] {
        let change = update(named(name)).1.get_document("$set").unwrap();
        assert_eq!(change.values().collect::<Vec<_>>(), [&marker], "{name}");
    }
}

#[tokio::test]
async fn a_new_open_is_recorded_with_its_agent() {
    let case = case();
    let (ended, sent) = run(&case, None, done()).await;
    let next = case.next();
    assert_eq!(recorded(ended), next);
    assert_eq!(writes(&sent), WRITES);
    held(&case, &sent);
    let write = sent.iter().find(|command| step(command) == WRITES[0]);
    let (filter, change) = update(write.unwrap());
    let named = doc! {
        "_id": "agt_fixture", "revision": 11_i64, "last_seq": 2_i64,
        "record.conversation.last_seq": 2_i64, "status": "restarting",
        "op_lease": record_bson(&case.base.lease).unwrap(),
        "channel_reuse_cleanup_execution": {"$exists": false},
        "channel_history_seal": {"$exists": false},
        (DISPATCH_FIELD): {"$exists": false},
        "$expr": live_restart_expression(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
    };
    assert_eq!(filter, &named);
    assert_eq!(change.len(), 1);
    let mut fields = change.get_document("$set").unwrap().clone();
    let proof = fields.remove(INTEGRITY_FIELD).unwrap();
    let proof = proof.as_document().unwrap();
    assert_eq!(proof.get_i64("head_seq").unwrap(), 2);
    assert_eq!(proof.get_i64("bound_agent_revision").unwrap(), 12);
    let mut expected = agent_replacement_fields(&next).unwrap();
    expected.insert(DISPATCH_FIELD, record_bson(&case.request.open).unwrap());
    assert_eq!(fields, expected);
    // Every command belongs to one transaction of the session.
    let first = &sent[0];
    for command in &sent {
        assert_eq!(command.get("lsid"), first.get("lsid"));
        assert_eq!(command.get("txnNumber"), first.get("txnNumber"));
    }
}

#[tokio::test]
async fn every_receipt_of_another_effect_stays_in_its_order() {
    use CapacityEffect::*;
    let cases: [(&[CapacityEffect], &[usize]); 4] = [
        (&[], &[]),
        (&[OpenConversation, CloseProcess], &[]),
        (&[RemoveHome, RemoveWorktree], &[0, 1]),
        (
            &[
                OpenConversation,
                AddWorktree,
                CloseProcess,
                MaterializeHome,
                RemoveHome,
            ],
            &[1, 3, 4],
        ),
    ];
    for (effects, kept) in cases {
        assert_eq!(kept_receipts(effects), kept);
    }
    let case = case().with(|case| {
        case.base.agent.work.receipts = vec![
            receipt(AgentEffect::AddWorktree),
            receipt(AgentEffect::OpenConversation),
            receipt(AgentEffect::MaterializeHome),
            receipt(AgentEffect::CloseProcess),
        ];
    });
    let (ended, _) = run(&case, None, done()).await;
    let mut next = case.next();
    next.work.receipts = vec![
        receipt(AgentEffect::AddWorktree),
        receipt(AgentEffect::MaterializeHome),
    ];
    assert_eq!(recorded(ended), next);
}

#[tokio::test]
async fn only_an_open_and_a_close_leave_the_receipts() {
    // A new effect does not compile here until it has its own answer.
    let leaves = |effect| match effect {
        AgentEffect::AddWorktree => false,
        AgentEffect::MaterializeHome => false,
        AgentEffect::OpenConversation => true,
        AgentEffect::CloseProcess => true,
        AgentEffect::RemoveHome => false,
        AgentEffect::RemoveWorktree => false,
    };
    let effects = [
        AgentEffect::AddWorktree,
        AgentEffect::MaterializeHome,
        AgentEffect::OpenConversation,
        AgentEffect::CloseProcess,
        AgentEffect::RemoveHome,
        AgentEffect::RemoveWorktree,
    ];
    for effect in effects {
        assert_eq!(
            receipt(effect).is_process_effect(),
            leaves(effect),
            "{effect:?}"
        );
    }
    let alone = effects.map(|effect| vec![effect]);
    for stored in alone.into_iter().chain([effects.to_vec()]) {
        let mut case = case();
        case.base.agent.work.receipts = stored.iter().copied().map(receipt).collect();
        let case = case.claimed();
        let (ended, _) = run(&case, None, done()).await;
        let mut next = case.next();
        let kept = stored.iter().copied().filter(|&effect| !leaves(effect));
        next.work.receipts = kept.map(receipt).collect();
        assert_eq!(recorded(ended), next, "{stored:?}");
    }
}

#[tokio::test]
async fn a_recorded_open_is_used_again_without_a_write() {
    let new = case();
    let case = new.recorded(&new.request.open);
    let (ended, sent) = run(&case, None, done()).await;
    assert_eq!(recorded(ended), case.base.agent);
    assert_eq!(writes(&sent), WRITES[1..]);
    held(&case, &sent);
    let reads = sent.iter().filter(|command| step(command) == "find agents");
    let live = reads.last().unwrap().get_document("filter").unwrap();
    let named = doc! {
        "_id": "agt_fixture", "status": "restarting",
        "op_lease": record_bson(&case.base.lease).unwrap(),
        "$expr": live_restart_expression(),
    };
    assert_eq!(live, &named);
    // The lease has ended on the clock of the server.
    let own = Some(("find agents", 1, nothing("agents")));
    let (ended, sent) = run(&case, own, done()).await;
    assert_eq!(error(ended), SandboxStoreError::Conflict);
    assert_eq!(writes(&sent), [ABORTED]);
}

#[tokio::test]
async fn another_open_is_refused() {
    let equal = |left: &u64, right: &u64| left == right;
    for (stored, expected) in [
        (None, DispatchStep::Write),
        (Some(&7), DispatchStep::Repeat),
        (Some(&8), DispatchStep::Refuse),
    ] {
        assert_eq!(dispatch_step(stored, &7, equal), expected);
    }
    let new = case();
    let mut elsewhere = new.request.open.options.clone();
    elsewhere.working_directory = "/home/elsewhere".into();
    let effect = new.request.open.operation_id.clone();
    let other = AgentOpenRequest::new(effect, elsewhere, Some(CONVERSATION.into()));
    let case = new.recorded(&other);
    let (ended, sent) = run(&case, None, done()).await;
    assert_eq!(error(ended), SandboxStoreError::Conflict);
    assert_eq!(writes(&sent), [ABORTED]);
}

fn permits(
    lease: &ActiveOpLease,
    times: (Option<u64>, Option<u64>),
    parents: &DispatchParents<'_, u8, u8>,
    asked: [bool; 4],
) -> bool {
    let times = DispatchTimes {
        updated: times.0,
        dispatched: times.1,
    };
    let [request, options, retained, qualified] = asked;
    dispatch_permitted(
        &lease.observe(),
        times,
        parents,
        || request,
        || options,
        || retained,
        || qualified,
    )
}

#[test]
fn every_condition_of_an_open_is_needed() {
    let lease = case().base.lease;
    let parents = DispatchParents {
        sandbox: SandboxStatus::Active,
        operation: None,
        capture: None,
        delivered: true,
        workspace: WorkspaceStatus::Ready,
        worktree_revision: 1,
        source_revision: 1,
    };
    let at = AT_MS as u64 / 1_000;
    let (now, all) = ((Some(at), Some(at)), [true; 4]);
    assert!(permits(&lease, now, &parents, all));
    for missing in 0..4 {
        let mut asked = all;
        asked[missing] = false;
        assert!(!permits(&lease, now, &parents, asked), "{missing}");
    }
    for (times, expected) in [
        ((Some(at - 1), Some(at)), true),
        ((Some(at + 1), Some(at)), false),
        ((None, Some(at)), false),
        ((Some(at), None), false),
        // The lease ends after five seconds.
        ((Some(at), Some(at + 4)), true),
        ((Some(at), Some(at + 5)), false),
        ((Some(at), Some(u64::MAX)), false),
    ] {
        assert_eq!(permits(&lease, times, &parents, all), expected, "{times:?}");
    }
    for sandbox in [
        SandboxStatus::Provisioning,
        SandboxStatus::Active,
        SandboxStatus::Pausing,
        SandboxStatus::Paused,
        SandboxStatus::Reviving,
        SandboxStatus::Rotating,
        SandboxStatus::Retiring,
        SandboxStatus::Failed,
        SandboxStatus::Retired,
    ] {
        let parents = DispatchParents { sandbox, ..parents };
        let expected = sandbox == SandboxStatus::Active;
        assert_eq!(permits(&lease, now, &parents, all), expected, "{sandbox:?}");
    }
    for workspace in [
        WorkspaceStatus::Preparing,
        WorkspaceStatus::Ready,
        WorkspaceStatus::Removing,
        WorkspaceStatus::Failed,
        WorkspaceStatus::Removed,
    ] {
        let parents = DispatchParents {
            workspace,
            ..parents
        };
        let expected = workspace == WorkspaceStatus::Ready;
        let permitted = permits(&lease, now, &parents, all);
        assert_eq!(permitted, expected, "{workspace:?}");
    }
}

#[tokio::test]
async fn an_open_is_permitted_only_to_a_live_restart_on_its_own_parents() {
    let case = case();
    let changes: [(&str, fn(&mut Case)); 17] = [
        ("phase", |other| {
            other.base.lease.phase = OpExecPhase::FencingRollback;
        }),
        ("end of the lease", |other| {
            other.base.lease.lease_until_ms = AT_MS;
        }),
        ("deadline", |other| {
            other.base.lease.deadline_at_ms = AT_MS;
        }),
        ("later change", |other| {
            other.base.agent.updated_at = LATER.into();
        }),
        ("unreadable time", |other| {
            other.request.dispatched_at = "yesterday".into();
        }),
        ("sandbox", |other| {
            other.base.sandbox.status = SandboxStatus::Reviving;
        }),
        ("sandbox operation", |other| {
            let kind = MajorOpKind::PauseSandbox;
            let member = "member".to_owned();
            other.base.sandbox.lifecycle.op_lease =
                ActiveOpLease::successor(None, "pause".into(), kind, member, 1_000);
        }),
        ("checkpoint", |other| {
            other.base.sandbox.lifecycle.checkpoint_capture =
                capturing().lifecycle.checkpoint_capture;
        }),
        ("credential", |other| {
            other.base.sandbox.credential.delivered = false;
        }),
        ("runtime", |other| {
            let runtime = other.base.sandbox.runtime.as_mut().unwrap();
            runtime.boot_id = Some("f".repeat(32));
        }),
        ("workspace", |other| {
            other.base.workspace.status = WorkspaceStatus::Removing;
        }),
        ("worktree revision", |other| {
            other.base.worktree.revision = 2;
        }),
        ("worktree", |other| {
            other.base.worktree.status = WorktreeStatus::Removing;
        }),
        ("incarnation", |other| {
            let open = &other.request.open;
            let effect = AgentProcessAction::Open.operation_id("agt_fixture", 5);
            let resumed = open.resume_conversation.clone();
            other.request.open = AgentOpenRequest::new(effect, open.options.clone(), resumed);
        }),
        ("conversation", |other| {
            let open = &other.request.open;
            let (effect, options) = (open.operation_id.clone(), open.options.clone());
            other.request.open = AgentOpenRequest::new(effect, options, Some("other".into()));
        }),
        ("options", |other| {
            let mut open = other.request.open.clone();
            open.options.working_directory = "/home/elsewhere".into();
            let (effect, resumed) = (open.operation_id, open.resume_conversation);
            other.request.open = AgentOpenRequest::new(effect, open.options, resumed);
        }),
        ("digest", |other| {
            other.request.open.request_sha256 = "0".repeat(64);
        }),
    ];
    for (name, change) in changes {
        let other = case.with(change);
        let (ended, sent) = run(&other, None, done()).await;
        assert_eq!(ended.err(), Some(SandboxStoreError::Conflict), "{name}");
        assert_eq!(writes(&sent), [ABORTED], "{name}");
    }
}

#[tokio::test]
async fn only_the_claimed_restart_is_dispatched() {
    let case = case();
    let mut agent = case.request.clone();
    agent.claimed.revision = 10;
    let mut acceptance = case.request.clone();
    acceptance.work.acceptance.revision = 8;
    let mut lease = case.request.clone();
    lease.work.lease.lease_until_ms += 1;
    let mut open = case.request.clone();
    open.work.dispatched_open = Some(open.open.clone());
    for (name, request) in [
        ("agent", agent),
        ("acceptance", acceptance),
        ("lease", lease),
        ("open", open),
    ] {
        let end = (done(), Some(TIME));
        let (ended, sent) = run_on(&request, case.lineage(), None, end).await;
        assert_eq!(error(ended), SandboxStoreError::Conflict, "{name}");
        assert_eq!(writes(&sent), [ABORTED], "{name}");
    }
    let own = Some(("find agents", 0, nothing("agents")));
    let (ended, _) = run(&case, own, done()).await;
    assert_eq!(error(ended), SandboxStoreError::NotFound);
    let mut unreadable = case.lineage();
    unreadable[0].insert("record", 7);
    let end = (done(), Some(TIME));
    let (ended, sent) = run_on(&case.request, unreadable, None, end).await;
    assert!(matches!(error(ended), SandboxStoreError::Corrupt(_)));
    assert_eq!(writes(&sent), [ABORTED]);
}

#[tokio::test]
async fn a_revision_beyond_the_stored_range_is_corrupt() {
    let case = case().with(|other| other.base.agent.revision = i64::MAX as u64);
    let (ended, sent) = run(&case, None, done()).await;
    assert!(matches!(error(ended), SandboxStoreError::Corrupt(_)));
    assert_eq!(writes(&sent), [ABORTED]);
}

#[tokio::test]
async fn a_segmented_log_gets_a_publication_and_no_legacy_write() {
    let case = case();
    let mut lineage = case.lineage();
    lineage[0].remove(INTEGRITY_FIELD);
    lineage[0].extend(doc! {
        "document_schema_version": 2_i64, "agent_log_format": FORMAT,
        "agent_log_incarnation": incarnation(&case.base.agent), "agent_log_head_revision": 4_i64,
    });
    // The peer has no head of this log, so the publication is refused before its first write.
    let end = (done(), Some(TIME));
    let (ended, sent) = run_on(&case.request, lineage, None, end).await;
    assert!(ended.is_err());
    assert_eq!(writes(&sent), [ABORTED]);
    let reads = sent.iter().filter(|command| step(command) == "find agents");
    assert_eq!(reads.count(), 2, "the publication reads its own source");
}

#[tokio::test]
async fn a_lost_or_failed_write_ends_the_transaction_at_its_place() {
    let case = case();
    let stopped = |index: usize| {
        let mut expected = WRITES[..=index].to_vec();
        expected.push(ABORTED);
        expected
    };
    for index in [0, 2, 3, 4] {
        let own = Some((WRITES[index], 0, missed()));
        let (ended, sent) = run(&case, own, done()).await;
        assert_eq!(error(ended), SandboxStoreError::Conflict, "{index}");
        assert_eq!(writes(&sent), stopped(index), "{index}");
    }
    for index in 0..5 {
        let own = Some((WRITES[index], 0, refused("no write")));
        let (ended, sent) = run(&case, own, done()).await;
        let SandboxStoreError::Unavailable(detail) = error(ended) else {
            panic!("{index}: another answer");
        };
        assert!(detail.contains("no write"), "{index}: {detail}");
        assert_eq!(writes(&sent), stopped(index), "{index}");

        let own = Some((WRITES[index], 0, transient()));
        let (ended, sent) = run(&case, own, done()).await;
        assert!(matches!(ended, Ok(DispatchAttempt::Again)), "{index}");
        assert_eq!(writes(&sent), stopped(index), "{index}");
    }
    // Each read of the transaction is judged in the same way.
    for name in [
        "find agents",
        "find worktrees",
        "find workspaces",
        "find sandboxes",
    ] {
        let (ended, _) = run(&case, Some((name, 0, refused("no read"))), done()).await;
        let SandboxStoreError::Unavailable(detail) = error(ended) else {
            panic!("{name}: another answer");
        };
        assert!(detail.contains("no read"), "{name}: {detail}");
        let (ended, _) = run(&case, Some((name, 0, transient())), done()).await;
        assert!(matches!(ended, Ok(DispatchAttempt::Again)), "{name}");
    }
}

#[tokio::test]
async fn a_session_that_cannot_start_reports_its_error() {
    let case = case();
    let peer = Peer::start(|_| None).await;
    let (log, core) = (HistoryLog::new(&peer, Ok(vec![])), peer.store());
    let mut session = peer.client.start_session().await.unwrap();
    // The first transaction of this session is still open.
    TransactionScope::start(&mut session).await.unwrap();
    let ended = attempt((log.logs(), &core), &STEPS, &case.request, &mut session).await;
    assert!(matches!(error(ended), SandboxStoreError::Unavailable(_)));
    assert!(peer.sent().is_empty());
}

#[tokio::test]
async fn a_commit_decides_what_happens_next() {
    for written in [true, false] {
        let end = |resolution| dispatch_end(written, resolution);
        assert_eq!(end(CommitResolution::Committed), DispatchEnd::Recorded);
        assert_eq!(end(CommitResolution::Retry(1)), DispatchEnd::Again);
        assert_eq!(end(CommitResolution::Failed(2)), DispatchEnd::Failed(2));
        let unknown = if written {
            DispatchEnd::ReadBack(3)
        } else {
            DispatchEnd::Again
        };
        assert_eq!(end(CommitResolution::Unknown(3)), unknown);
    }
    let new = case();
    let repeated = new.recorded(&new.request.open);
    for (case, written) in [(&new, true), (&repeated, false)] {
        let (ended, _) = run(case, None, transient()).await;
        assert!(matches!(ended, Ok(DispatchAttempt::Again)), "{written}");
        let (ended, _) = run(case, None, refused("no commit")).await;
        let SandboxStoreError::Unavailable(detail) = error(ended) else {
            panic!("{written}: another answer");
        };
        assert!(detail.contains("no commit"), "{detail}");
        let (ended, sent) = run(case, None, unknown()).await;
        match ended {
            Ok(DispatchAttempt::Unconfirmed(_)) => assert!(written),
            Ok(DispatchAttempt::Again) => assert!(!written),
            _ => panic!("{written}: another answer"),
        }
        assert!(!writes(&sent).contains(&ABORTED.to_owned()), "{written}");
    }
    // Without a time of the server nothing can be read back.
    let untimed = (unknown(), None);
    let (ended, _) = run_on(&new.request, new.lineage(), None, untimed).await;
    let SandboxStoreError::Unavailable(detail) = error(ended) else {
        panic!("another answer");
    };
    assert!(detail.contains("no answer"), "{detail}");
}

/// Look for the record of this case on these rows after a commit without an answer.
async fn looked_up(
    case: &Case,
    reply: Result<Option<Document>, Document>,
) -> (Result<Agent, SandboxStoreError>, Vec<Document>) {
    let (ended, _) = run(case, None, unknown()).await;
    let Ok(DispatchAttempt::Unconfirmed(unconfirmed)) = ended else {
        panic!("the commit has an answer");
    };
    let peer = Peer::start(move |command| match &reply {
        Ok(row) => found(command, row.iter().cloned().collect()),
        Err(refused) => Some(refused.clone()),
    })
    .await;
    let (log, core) = (HistoryLog::new(&peer, Ok(vec![])), peer.store());
    let answer = read_back((log.logs(), &core), LINEAGE, &case.request, *unconfirmed).await;
    (answer, peer.sent())
}

#[tokio::test]
async fn an_unconfirmed_record_is_read_at_its_own_time() {
    for (found, proved) in [(None, true), (Some(true), true), (Some(false), false)] {
        assert_eq!(publication_proved(found), proved);
    }
    let case = case();
    let mut kept = case.recorded(&case.request.open);
    kept.base.agent = case.next();
    let next = kept.base.agent.clone();
    let (answer, sent) = looked_up(&case, Ok(Some(kept.row()))).await;
    assert_eq!(answer.unwrap(), next);
    assert_eq!(sent.len(), 1);
    assert_eq!(step(&sent[0]), "find agents");
    let filter = sent[0].get_document("filter").unwrap();
    assert_eq!(filter, &doc! {"_id": "agt_fixture"});
    let concern = sent[0].get_document("readConcern").unwrap();
    assert_eq!(concern.get_str("level").unwrap(), "snapshot");
    assert_eq!(concern.get_timestamp("atClusterTime").unwrap(), TIME);

    let (answer, _) = looked_up(&case, Ok(None)).await;
    assert_eq!(answer, Err(SandboxStoreError::NotFound));
    let mut later = kept.clone();
    later.base.agent.revision = 13;
    let mut accepted = kept.clone();
    accepted.base.accepted.accepted_at = "2026-01-01T00:01:01Z".into();
    for (name, other) in [("agent", later), ("acceptance", accepted)] {
        let (answer, _) = looked_up(&case, Ok(Some(other.row()))).await;
        assert_eq!(answer, Err(SandboxStoreError::Conflict), "{name}");
    }
    // The Agent owes an Open that its row does not hold.
    let mut unsent = kept.row();
    unsent.remove(DISPATCH_FIELD);
    let (answer, _) = looked_up(&case, Ok(Some(unsent))).await;
    assert!(matches!(answer, Err(SandboxStoreError::Corrupt(_))));
    let (answer, _) = looked_up(&case, Err(refused("no read"))).await;
    let Err(SandboxStoreError::Unavailable(detail)) = answer else {
        panic!("the failed read is lost");
    };
    assert!(detail.contains("no read"), "{detail}");
}

#[tokio::test]
async fn only_the_claimed_agent_gives_its_work() {
    let case = case();
    let load = |reply: Document, claimed: Agent| async move {
        let peer = Peer::start(move |_| Some(reply.clone())).await;
        let work = load_restart_work(&peer.store(), LINEAGE, &claimed).await;
        (work, peer.sent())
    };
    let mut row = nothing("agents");
    let cursor = row.get_document_mut("cursor").unwrap();
    cursor.insert("firstBatch", vec![case.row()]);
    let (work, sent) = load(row.clone(), case.base.agent.clone()).await;
    assert_eq!(work.unwrap(), case.request.work);
    assert_eq!(sent.len(), 1);
    let filter = sent[0].get_document("filter").unwrap();
    assert_eq!(filter, &doc! {"_id": "agt_fixture"});

    let mut other = case.base.agent.clone();
    other.revision = 10;
    let (work, _) = load(row, other).await;
    assert_eq!(work.unwrap_err(), SandboxStoreError::Conflict);
    let (work, _) = load(nothing("agents"), case.base.agent.clone()).await;
    assert_eq!(work.unwrap_err(), SandboxStoreError::NotFound);
    let (work, _) = load(refused("no read"), case.base.agent.clone()).await;
    let Err(SandboxStoreError::Unavailable(detail)) = work else {
        panic!("the failed read is lost");
    };
    assert!(detail.contains("no read"), "{detail}");
}
