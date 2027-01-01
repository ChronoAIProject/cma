//! A settled owner Stop stays closed on the runtime after a Pause and a Revive, with real rows and reads.
use super::{
    mongo_peer::{found, Peer},
    publication_parents::sent_filter,
    receiver_pause::{
        binding, digest, failed_revive, identity, lease, paused, paused_at, revived, revived_as,
        updated, Case,
    },
    stop_evidence::{acknowledged, parts, rolled_back, Receipt},
};
use cma_core_store::{
    agent_log_segments::transaction_scope::TransactionScope,
    agent_receiver_pause::RevivePauseProof,
    agent_stop_evidence::{read_stop_evidence, OWNER_STOP_ACKNOWLEDGEMENT, ROLLBACK_STOP_FINALITY},
    agent_stop_runtime::{
        capture_pause_proof_for_revive,
        carry::{carry_owner_stop_closure, ClosureReaders, ReviveClosureEvidence},
        historical_relay_binding, qualify_restart_runtime,
        repair::restore_rollback_closure,
        rules::{revive_step, ReviveStep},
        FIELD, PAUSE_PROOF,
    },
    sandbox_storage::event_records::event_document,
    sandbox_transactions::ApplyError,
    work_schema::envelope::query,
};
use layer2_core::sandbox::{
    lifecycle::MajorOpKind,
    store::{
        AgentRestartSource, AgentRuntimeLineage, AgentStopReceipt, SandboxStoreError, MAX_PAGE_SIZE,
    },
    Agent, AgentStatus, RuntimeBinding, Sandbox, SandboxEvent, SandboxEventKind,
};
use layer3_adapter::wire::v4::RuntimeIdentity;
use mongodb::bson::{deserialize_from_bson, doc, serialize_to_bson, Bson, Document};
use std::collections::BTreeSet;

/// The time at which every binding of these Sandboxes was made.
const BOUND: &str = "2026-12-31T00:00:00Z";
/// The start on which the Agent was stopped, a second before its Stop ended.
const STARTED: &str = "2026-09-05T00:00:44Z";

const READERS: ClosureReaders<Receipt> = ClosureReaders {
    agent: read_agent,
    stop: parts,
};

fn read_agent(row: &Document) -> Result<Agent, SandboxStoreError> {
    let corrupt = |error: String| SandboxStoreError::Corrupt(error);
    let record = row.get("record").cloned().unwrap_or(Bson::Null);
    let mut agent: Agent =
        deserialize_from_bson(record).map_err(|error| corrupt(error.to_string()))?;
    let fence = row
        .get_document("op_lease")
        .and_then(|lease| lease.get_i64("op_fence"));
    agent.hydrate_operation_fence(fence.unwrap().try_into().unwrap());
    Ok(agent)
}

fn bson(value: &impl serde::Serialize) -> Bson {
    serialize_to_bson(value).unwrap()
}

/// Replace one stored value.
fn set(row: &mut Document, path: &str, value: impl Into<Bson>) {
    let mut fields: Vec<_> = path.split('.').collect();
    let last = fields.pop().unwrap();
    let parent = fields
        .into_iter()
        .fold(row, |row, field| row.get_document_mut(field).unwrap());
    parent.insert(last, value.into());
}

fn conflict<T>(result: Result<T, SandboxStoreError>) -> bool {
    matches!(result, Err(SandboxStoreError::Conflict))
}

fn corrupt<T>(result: Result<T, SandboxStoreError>) -> bool {
    matches!(result, Err(SandboxStoreError::Corrupt(_)))
}

pub(super) fn lineage(parent: &Sandbox, generation: u64, boot: &str) -> AgentRuntimeLineage {
    AgentRuntimeLineage {
        sandbox_id: parent.id.clone(),
        generation,
        home_identity: identity(parent),
        boot_id: boot.into(),
    }
}

/// The stored Agent whose Stop ended on this start of the Sandbox.
pub(super) fn stopped(
    (mut agent, _, mut row): (
        Agent,
        layer2_core::sandbox::lifecycle::ActiveOpLease,
        Document,
    ),
    parent: &Sandbox,
    generation: u64,
    boot: &str,
) -> (Agent, Document) {
    agent.sandbox_id = parent.id.clone();
    agent.revision = 9;
    agent.conversation.runtime_generation = Some(2);
    let runtime = RuntimeIdentity {
        sandbox_id: parent.id.to_string(),
        generation,
        boot_id: boot.into(),
        home_identity: identity(parent),
    };
    if row.contains_key(OWNER_STOP_ACKNOWLEDGEMENT) {
        let own = format!("{OWNER_STOP_ACKNOWLEDGEMENT}.stop.runtime");
        set(&mut row, &own, bson(&lineage(parent, generation, boot)));
    }
    for proof in [OWNER_STOP_ACKNOWLEDGEMENT, ROLLBACK_STOP_FINALITY] {
        if row.contains_key(proof) {
            let named = format!("{proof}.receipt.provenance.runtime");
            set(&mut row, &named, bson(&runtime));
        }
    }
    row.insert("_id", agent.id.as_str());
    row.insert("record", bson(&agent));
    (agent, row)
}

pub(super) fn stop_of(agent: &Agent, row: &Document) -> AgentStopReceipt {
    let read = read_stop_evidence(row, agent, parts).unwrap();
    read.unwrap().stop
}

fn pause_of(case: &Case) -> RevivePauseProof {
    RevivePauseProof::capture(&case.row, &case.parent).unwrap()
}

/// The closure as it is stored: the binding of the Stop, the Pause after it and the present start.
fn closure(
    (agent, stop): (&Agent, &AgentStopReceipt),
    stopped: &RuntimeBinding,
    paused: &Case,
    revived: &Case,
) -> Document {
    let running = revived.parent.runtime.as_ref().unwrap();
    let (generation, boot) = (running.provision_generation, running.boot_id.as_deref());
    doc! {
        "stop": bson(stop),
        "stopped_revision": 9_i64,
        "worktree_id": agent.worktree_id.as_str(),
        "conversation_id": "kept-conversation",
        "incarnation": 2_i64,
        "runtime": bson(&lineage(&revived.parent, generation.unwrap(), boot.unwrap())),
        "stop_binding": bson(stopped),
        "pause": bson(&pause_of(paused)),
        "revive_operation_id": "revive",
        "revive_fence": 9_i64,
        "dispatch_sha256": digest("d"),
        "receipt_sha256": digest("e"),
    }
}

/// A Sandbox that was revived after its third start, and the Agent that was stopped on that start.
pub(super) struct Closed {
    paused: Case,
    pub(super) revived: Case,
    pub(super) agent: Agent,
    pub(super) row: Document,
    stop: AgentStopReceipt,
}

pub(super) fn closed() -> Closed {
    let (paused, revived) = (paused(), revived());
    let (agent, row) = stopped(rolled_back(), &paused.parent, 3, "first");
    let stop = stop_of(&agent, &row);
    Closed {
        paused,
        revived,
        agent,
        row,
        stop,
    }
}

impl Closed {
    /// The closure that proves this Stop on the fourth start.
    pub(super) fn proof(&self) -> Document {
        let stopped = binding(3, "first", "before");
        let own = (&self.agent, &self.stop);
        closure(own, &stopped, &self.paused, &self.revived)
    }

    fn qualified(
        &self,
        proof: impl Into<Bson>,
    ) -> Result<Option<AgentRuntimeLineage>, SandboxStoreError> {
        let mut row = self.row.clone();
        row.insert(FIELD, proof);
        qualify_restart_runtime(&row, &self.agent, &self.revived.parent, &self.stop)
    }
}

#[test]
fn a_closure_counts_only_for_its_own_stop() {
    let case = closed();
    let second = lineage(&case.revived.parent, 4, "second");
    assert_eq!(case.qualified(case.proof()).unwrap(), Some(second));

    let changes: [(&str, Bson); 21] = [
        ("stop.agent_id", "other".into()),
        ("stop.operation_id", "other".into()),
        ("stop.originating_fence", 77_i64.into()),
        ("stop.completed_at", "2026-09-05T00:00:46Z".into()),
        ("stopped_revision", 8_i64.into()),
        ("worktree_id", "other".into()),
        ("conversation_id", "other".into()),
        ("incarnation", 3_i64.into()),
        ("incarnation", 0_i64.into()),
        ("runtime.generation", 3_i64.into()),
        ("runtime.generation", 5_i64.into()),
        ("runtime.boot_id", "".into()),
        ("runtime.home_identity", "other".into()),
        ("pause.runtime.generation", 2_i64.into()),
        ("pause.runtime.home_identity", "other".into()),
        ("stop_binding.provision_generation", 4_i64.into()),
        ("stop_binding.boot_id", "second".into()),
        ("revive_operation_id", "pause".into()),
        ("revive_fence", 8_i64.into()),
        ("dispatch_sha256", "d".repeat(63).into()),
        ("receipt_sha256", "g".repeat(64).into()),
    ];
    for (path, value) in changes {
        let mut proof = case.proof();
        set(&mut proof, path, value.clone());
        assert!(conflict(case.qualified(proof)), "{path} {value}");
    }
    let read = |row: &Document, agent: &Agent, parent: &Sandbox| {
        qualify_restart_runtime(row, agent, parent, &case.stop)
    };
    let parent = &case.revived.parent;
    assert!(conflict(read(&case.row, &case.agent, parent)), "no closure");
    assert!(corrupt(case.qualified("malformed")));

    // The runtime of the Stop needs no closure, and another Agent state never reads one.
    let mut row = case.row.clone();
    row.insert(FIELD, "malformed");
    let mut running = parent.clone();
    running.runtime = Some(binding(3, "first", "before"));
    assert_eq!(read(&row, &case.agent, &running).unwrap(), None);
    let mut failed = case.agent.clone();
    failed.status = AgentStatus::Failed;
    assert!(conflict(read(&row, &failed, parent)));
    let mut unnamed = case.agent.clone();
    unnamed.stop_reason = None;
    assert!(conflict(read(&row, &unnamed, parent)));
    let mut working = case.agent.clone();
    working.hydrate_operation_lease(Some(lease("stop", MajorOpKind::StopAgent, 9)));
    assert!(conflict(read(&row, &working, parent)));
}

#[test]
fn a_relay_reads_the_binding_of_its_own_stop() {
    let case = closed();
    let source = AgentRestartSource {
        conversation_id: "kept-conversation".into(),
        stop: case.stop.clone(),
        qualified_runtime: Some(lineage(&case.revived.parent, 4, "second")),
        worktree_revision: 1,
        workspace_revision: 1,
        sandbox_revision: 1,
    };
    let row = doc! {FIELD: case.proof()};
    let found = historical_relay_binding(&row, &source).unwrap();
    assert_eq!(found, binding(3, "first", "before"));

    let changes: [(&str, fn(&mut AgentRestartSource)); 6] = [
        ("no runtime", |source| source.qualified_runtime = None),
        ("start", |source| {
            source.qualified_runtime.as_mut().unwrap().generation = 5
        }),
        ("boot", |source| {
            source.qualified_runtime.as_mut().unwrap().boot_id = "first".into()
        }),
        ("Stop", |source| source.stop.operation_id = "other".into()),
        ("runtime of the Stop", |source| {
            source.stop.runtime.generation = 2
        }),
        ("conversation", |source| {
            source.conversation_id = "other".into()
        }),
    ];
    for (name, change) in changes {
        let mut other = source.clone();
        change(&mut other);
        assert!(conflict(historical_relay_binding(&row, &other)), "{name}");
    }
    for (path, value) in [
        ("stop_binding.provision_generation", Bson::Int64(4)),
        ("stop_binding.boot_id", "second".into()),
    ] {
        let mut other = row.clone();
        set(&mut other, &format!("{FIELD}.{path}"), value);
        assert!(
            conflict(historical_relay_binding(&other, &source)),
            "{path}"
        );
    }
    assert!(conflict(historical_relay_binding(&doc! {}, &source)));
    let damaged = doc! {FIELD: Bson::Null};
    assert!(corrupt(historical_relay_binding(&damaged, &source)));
}

#[test]
fn a_new_revive_keeps_the_pause_of_a_rolled_back_one() {
    let case = paused();
    let pause = bson(&pause_of(&case));
    let captured = capture_pause_proof_for_revive(&case.row, &case.parent, None).unwrap();
    assert_eq!(bson(&captured.unwrap()), pause);

    let mut failed = failed_revive();
    let held = lease("pause", MajorOpKind::PauseSandbox, 8);
    let revive = lease("revive", MajorOpKind::ReviveSandbox, 8);
    let read = |case: &Case, predecessor| {
        capture_pause_proof_for_revive(&case.row, &case.parent, predecessor)
            .map(|proof| proof.map(|proof| bson(&proof)))
            .map_err(|error| match error {
                ApplyError::Domain(SandboxStoreError::Conflict) => "conflict",
                ApplyError::Domain(SandboxStoreError::Corrupt(_)) => "corrupt",
                _ => "other",
            })
    };
    for lost in [None, Some(Bson::Null)] {
        failed.row.remove(PAUSE_PROOF);
        failed
            .row
            .extend(lost.map(|lost| (PAUSE_PROOF.to_owned(), lost)));
        assert_eq!(read(&failed, Some(&held)), Err("conflict"));
        assert_eq!(read(&failed, Some(&revive)), Ok(None));
        assert_eq!(read(&failed, None), Ok(None));
    }
    failed.row.insert(PAUSE_PROOF, pause.clone());
    assert_eq!(read(&failed, Some(&held)), Ok(Some(pause)));
    let later = lease("pause", MajorOpKind::PauseSandbox, 9);
    assert_eq!(read(&failed, Some(&later)), Err("conflict"));
    assert_eq!(read(&failed, Some(&revive)), Err("conflict"));
    assert_eq!(read(&failed, None), Err("conflict"));
    failed.row.insert(PAUSE_PROOF, "malformed");
    assert_eq!(read(&failed, None), Err("corrupt"), "it is decoded first");
}

/// The Sandbox as a committed Revive leaves it, with the Pause that it followed.
fn committed(paused: &Case, revived: &Case) -> Document {
    let mut row = revived.stored();
    row.insert("op_revive_predecessor_operation", bson(&paused.lease()));
    row.insert(PAUSE_PROOF, bson(&pause_of(paused)));
    row
}

/// A peer that holds one Sandbox and these events.
async fn holding(parent: Document, events: Vec<Document>) -> Peer {
    Peer::start(move |command| match command.get_str("find") {
        Ok("sandboxes") => found(command, vec![parent.clone()]),
        Ok("sandbox_events") => found(command, events.clone()),
        _ => None,
    })
    .await
}

async fn repair(peer: &Peer, case: &Closed) -> (Result<bool, SandboxStoreError>, Document) {
    let (mut row, parent) = (case.row.clone(), &case.revived.parent);
    let store = peer.store();
    let answer =
        restore_rollback_closure(&store, &mut row, &case.agent, parent, &case.stop, None).await;
    (answer, row)
}

/// The commands after this repair inside a transaction.
async fn repair_in_scope(peer: &Peer, case: &Closed) -> (Document, Vec<Document>) {
    let (mut row, parent) = (case.row.clone(), &case.revived.parent);
    let mut session = peer.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    let (store, own) = (peer.store(), Some(&mut scope));
    let answer =
        restore_rollback_closure(&store, &mut row, &case.agent, parent, &case.stop, own).await;
    assert!(answer.unwrap());
    (row, peer.sent())
}

fn level(command: &Document) -> Option<&str> {
    command
        .get_document("readConcern")
        .ok()?
        .get_str("level")
        .ok()
}

#[tokio::test]
async fn a_repair_needs_a_stop_that_a_rollback_proved() {
    let case = closed();
    let peer = holding(committed(&case.paused, &case.revived), vec![]).await;
    let (answer, row) = repair(&peer, &case).await;
    assert!(answer.unwrap());
    let mut expected = case.row.clone();
    expected.insert(FIELD, case.proof());
    assert_eq!(row, expected);
    let sent = peer.sent();
    let [read] = &sent[..] else {
        panic!("one read is sent: {sent:?}");
    };
    let filter = doc! {
        "_id": "sbx_receiver", "owner": "owner", "status": "active",
        "revision": i64::try_from(case.revived.parent.revision).unwrap(),
    };
    assert_eq!(read.get_document("filter").unwrap(), &filter);
    let projection = doc! {
        "op_lease": 1, "op_committed_phase": 1, "op_terminal_result": 1,
        "op_revive_receiver_predecessor": 1, "op_revive_dispatch": 1,
        "op_revive_receipt_sha256": 1, "op_revive_predecessor_operation": 1, PAUSE_PROOF: 1,
    };
    assert_eq!(read.get_document("projection").unwrap(), &projection);
    assert_eq!(level(read), Some("majority"));

    let (scoped, sent) = repair_in_scope(&peer, &case).await;
    assert_eq!(scoped, expected);
    assert_eq!(sent.len(), 1);
    // A read in the scope names the versions of the row. Only a write asks for the maintenance.
    let filter = query(filter);
    assert_eq!(sent[0].get_document("filter").unwrap(), &filter);
    assert_eq!(sent[0].get_document("projection").unwrap(), &projection);
    assert!(!sent[0].get_bool("autocommit").unwrap());

    // Nothing is read for a Stop that needs no repair, and the row stays as it is.
    let changes: [(&str, fn(&mut Closed)); 6] = [
        ("no rollback", |case| {
            case.row.remove(ROLLBACK_STOP_FINALITY);
        }),
        ("acknowledged", |case| {
            case.row.insert(OWNER_STOP_ACKNOWLEDGEMENT, Bson::Null);
        }),
        ("not stopped", |case| {
            case.agent.status = AgentStatus::Failed
        }),
        ("still running", |case| {
            case.revived.parent.runtime = Some(binding(3, "first", "before"));
        }),
        ("repaired", |case| {
            case.row.insert(FIELD, case.proof());
        }),
        ("repaired later", |case| {
            let mut proof = case.proof();
            set(&mut proof, "stopped_revision", 10_i64);
            case.row.insert(FIELD, proof);
        }),
    ];
    for (name, change) in changes {
        let mut other = closed();
        change(&mut other);
        let (answer, row) = repair(&peer, &other).await;
        assert!(!answer.unwrap(), "{name}");
        assert_eq!(row, other.row, "{name}");
        assert!(peer.sent().is_empty(), "{name}");
    }
    let mut damaged = closed();
    damaged.row.insert(FIELD, "malformed");
    assert!(conflict(repair(&peer, &damaged).await.0));
    assert!(peer.sent().is_empty());

    let absent = Peer::start(|command| found(command, vec![])).await;
    assert!(conflict(repair(&absent, &case).await.0));
    let silent = Peer::start(|_| Some(doc! {"ok": 0, "code": 8000, "errmsg": "no answer"})).await;
    let failed = repair(&silent, &case).await.0;
    assert!(matches!(failed, Err(SandboxStoreError::Unavailable(_))));
}

#[tokio::test]
async fn a_repair_accepts_only_the_revive_after_its_own_pause() {
    let changes: [(&str, fn(&mut Document)); 11] = [
        ("no lease", |row| {
            row.remove("op_lease");
        }),
        ("unreadable lease", |row| {
            row.insert("op_lease", doc! {});
        }),
        ("no predecessor", |row| {
            row.remove("op_revive_predecessor_operation");
        }),
        ("no Pause", |row| {
            row.insert(PAUSE_PROOF, Bson::Null);
        }),
        ("no dispatch", |row| {
            row.remove("op_revive_dispatch");
        }),
        ("no digest of the dispatch", |row| {
            set(row, "op_revive_dispatch.payload_sha256", Bson::Null)
        }),
        ("no receipt", |row| {
            row.remove("op_revive_receipt_sha256");
        }),
        ("another predecessor", |row| {
            set(row, "op_revive_predecessor_operation.op_id", "other")
        }),
        ("a later predecessor", |row| {
            set(row, "op_revive_predecessor_operation.op_fence", 9_i64)
        }),
        ("another receipt of the Pause", |row| {
            let path = format!("{PAUSE_PROOF}.terminal.receipt_sha256");
            set(row, &path, digest("a"))
        }),
        ("another start of the Pause", |row| {
            set(row, &format!("{PAUSE_PROOF}.runtime.generation"), 2_i64)
        }),
    ];
    let case = closed();
    for (name, change) in changes {
        let mut row = committed(&case.paused, &case.revived);
        change(&mut row);
        let peer = holding(row, vec![]).await;
        assert!(conflict(repair(&peer, &case).await.0), "{name}");
    }
    let mut update = closed();
    update.revived = updated();
    let peer = holding(committed(&update.paused, &update.revived), vec![]).await;
    assert!(conflict(repair(&peer, &update).await.0), "an image update");

    let peer = holding(committed(&case.paused, &case.revived), vec![]).await;
    let changes: [fn(&mut Agent); 2] = [
        |agent| agent.conversation.conversation_id = None,
        |agent| agent.conversation.runtime_generation = None,
    ];
    for (index, change) in changes.into_iter().enumerate() {
        let mut other = closed();
        change(&mut other.agent);
        assert!(conflict(repair(&peer, &other).await.0), "{index}");
    }
}

fn event(seq: u64, kind: SandboxEventKind, appended_at: &str) -> Document {
    let event = SandboxEvent {
        sandbox_id: paused().parent.id,
        seq,
        appended_at: appended_at.into(),
        kind,
    };
    event_document(&event).unwrap()
}

/// The time of the present binding of a Sandbox that was revived twice since the Stop.
const PRESENT: &str = "2026-12-31T01:00:00Z";

/// The Agent of a Restart that was rolled back on the third start, two Revives ago.
fn revived_twice() -> Closed {
    let before = paused_at(2, "zero");
    let after = revived_as(before.clone(), "first");
    let (agent, mut row) = stopped(rolled_back(), &before.parent, 3, "first");
    let stop = stop_of(&agent, &row);
    let mut earlier = closure(
        (&agent, &stop),
        &binding(2, "zero", "before"),
        &before,
        &after,
    );
    set(&mut earlier, "stopped_revision", 8_i64);
    set(&mut earlier, "revive_fence", 7_i64);
    row.insert(FIELD, earlier);
    let paused = paused_at(4, "second");
    let mut revived = revived_as(paused.clone(), "third");
    revived.parent.runtime.as_mut().unwrap().bound_at = PRESENT.into();
    Closed {
        paused,
        revived,
        agent,
        row,
        stop,
    }
}

/// The start of each present, replaced and stopped runtime, the latest first.
fn revives() -> Vec<Document> {
    [(7, PRESENT), (5, BOUND), (3, STARTED)]
        .map(|(seq, at)| event(seq, SandboxEventKind::Revived, at))
        .to_vec()
}

#[tokio::test]
async fn a_repair_follows_the_revives_back_to_the_stop() {
    let case = revived_twice();
    let parent = committed(&case.paused, &case.revived);
    let peer = holding(parent.clone(), revives()).await;
    let (answer, row) = repair(&peer, &case).await;
    assert!(answer.unwrap());
    let mut original = binding(3, "first", "before");
    original.bound_at = STARTED.into();
    let own = (&case.agent, &case.stop);
    let expected = closure(own, &original, &case.paused, &case.revived);
    assert_eq!(row.get_document(FIELD).unwrap(), &expected);
    let runtime = qualify_restart_runtime(&row, &case.agent, &case.revived.parent, &case.stop);
    assert_eq!(
        runtime.unwrap(),
        Some(lineage(&case.revived.parent, 5, "third"))
    );

    let filter = doc! {
        "sandbox_id": "sbx_receiver",
        "record.kind.type": {"$in": [
            "revived", "rotated", "home_restored", "runtime_recovery_admitted",
            "runtime_recovery_quiesced", "failed",
        ]},
    };
    let sent = peer.sent();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].get_document("filter").unwrap(), &filter);
    assert_eq!(sent[1].get_document("sort").unwrap(), &doc! {"seq": -1});
    assert_eq!(sent[1].get_i64("limit").unwrap(), 3);
    assert_eq!(level(&sent[1]), Some("majority"));
    let (scoped, sent) = repair_in_scope(&peer, &case).await;
    assert_eq!(scoped, row);
    assert_eq!(sent.len(), 2);
    let filter = sent_filter("sandbox_events", &filter);
    assert_eq!(sent[1].get_document("filter").unwrap(), &filter);
    assert_eq!(sent[1].get_document("sort").unwrap(), &doc! {"seq": -1});
    assert_eq!(sent[1].get_i64("limit").unwrap(), 3);
    assert!(!sent[1].get_bool("autocommit").unwrap());

    // Every other history is refused, and the first difference decides.
    let revived = SandboxEventKind::Revived;
    let histories: [(&str, usize, Option<Document>); 6] = [
        ("one is missing", 2, None),
        (
            "another present start",
            0,
            Some(event(7, revived.clone(), BOUND)),
        ),
        (
            "another replaced start",
            1,
            Some(event(5, revived.clone(), PRESENT)),
        ),
        (
            "a start after the Stop",
            2,
            Some(event(3, revived.clone(), "2026-09-05T00:00:46Z")),
        ),
        ("no time", 2, Some(event(3, revived, "soon"))),
        (
            "no Revive",
            2,
            Some(event(3, SandboxEventKind::Created, STARTED)),
        ),
    ];
    for (name, index, changed) in histories {
        let mut events = revives();
        events.remove(index);
        events.splice(index..index, changed);
        let peer = holding(parent.clone(), events).await;
        assert!(conflict(repair(&peer, &case).await.0), "{name}");
    }
    let mut events = revives();
    events[2] = doc! {"_id": "malformed"};
    let peer = holding(parent.clone(), events.clone()).await;
    assert!(corrupt(repair(&peer, &case).await.0));
    events[1] = event(5, SandboxEventKind::Created, BOUND);
    let peer = holding(parent.clone(), events).await;
    assert!(
        conflict(repair(&peer, &case).await.0),
        "the first difference"
    );
    let kept = parent.clone();
    let silent = Peer::start(move |command| match command.get_str("find") {
        Ok("sandboxes") => found(command, vec![kept.clone()]),
        _ => Some(doc! {"ok": 0, "code": 8000, "errmsg": "no answer"}),
    })
    .await;
    let failed = repair(&silent, &case).await.0;
    assert!(matches!(failed, Err(SandboxStoreError::Unavailable(_))));

    // Only an earlier closure of the same slot, on the runtime of the Stop, leads back to it.
    let changes: [(&str, Bson); 9] = [
        ("runtime.boot_id", "other".into()),
        ("runtime.generation", 4_i64.into()),
        ("stop.agent_id", "other".into()),
        ("stop.workspace_id", "other".into()),
        ("worktree_id", "other".into()),
        ("conversation_id", "other".into()),
        ("revive_fence", 8_i64.into()),
        ("stop_binding.runtime_id", "other".into()),
        ("stop_binding.runtime_version", "after".into()),
    ];
    let peer = holding(parent, revives()).await;
    for (path, value) in changes {
        let mut other = revived_twice();
        set(&mut other.row, &format!("{FIELD}.{path}"), value);
        assert!(conflict(repair(&peer, &other).await.0), "{path}");
        assert_eq!(peer.sent().len(), 1, "{path}: no event is read");
    }
    let mut other = revived_twice();
    other.row.remove(FIELD);
    assert!(
        conflict(repair(&peer, &other).await.0),
        "no earlier closure"
    );
    assert_eq!(peer.sent().len(), 1);
}

#[tokio::test]
async fn a_repair_takes_the_time_of_the_earliest_revive() {
    use ReviveStep::{Continue, Refuse, UseThisTime};
    for (index, revived, at, step) in [
        (0, true, PRESENT, Continue),
        (1, true, BOUND, Continue),
        (2, true, STARTED, UseThisTime),
        (0, true, BOUND, Refuse),
        (1, true, PRESENT, Refuse),
        (2, false, STARTED, Refuse),
    ] {
        let found = revive_step((index, 3), revived, at, PRESENT, BOUND);
        assert_eq!(found, step, "event {index} at {at}");
    }
    // The Stop ended after the earliest Revive and before both others.
    let case = revived_twice();
    let parent = committed(&case.paused, &case.revived);
    let peer = holding(parent, revives()).await;
    let (answer, row) = repair(&peer, &case).await;
    assert!(answer.unwrap());
    let closure = row.get_document(FIELD).unwrap();
    let binding = closure.get_document("stop_binding").unwrap();
    assert_eq!(binding.get_str("bound_at").unwrap(), STARTED);
}

#[tokio::test]
async fn a_repair_reads_no_more_revives_than_one_page() {
    let page = u64::from(MAX_PAGE_SIZE);
    for (generation, reads) in [(page + 1, 2), (page + 2, 1)] {
        let mut case = revived_twice();
        case.paused = paused_at(generation, "second");
        case.revived = revived_as(case.paused.clone(), "third");
        let peer = holding(committed(&case.paused, &case.revived), revives()).await;
        assert!(conflict(repair(&peer, &case).await.0));
        let sent = peer.sent();
        assert_eq!(sent.len(), reads, "{generation}");
        if let Some(events) = sent.get(1) {
            assert_eq!(events.get_i64("limit").unwrap(), i64::from(MAX_PAGE_SIZE));
        }
    }
}

/// Carry the closures of these rows for the Revive of this Sandbox, after one change of its evidence.
async fn carry(
    peer: &Peer,
    case: &Closed,
    reopened: &BTreeSet<layer2_core::AgentId>,
    change: impl for<'a> FnOnce(&mut ReviveClosureEvidence<'a>),
) -> Result<(), ApplyError> {
    let (predecessor, revive) = (case.paused.lease(), case.revived.lease());
    let (dispatch, receipt) = (digest("d"), digest("e"));
    let home = identity(&case.paused.parent);
    let mut evidence = ReviveClosureEvidence {
        pause: pause_of(&case.paused),
        predecessor: &predecessor,
        revive: &revive,
        dispatch: &dispatch,
        receipt: &receipt,
        home: &home,
        boot: "second",
        generation: 4,
    };
    change(&mut evidence);
    let mut session = peer.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    let (current, next) = (&case.paused.parent, &case.revived.parent);
    let store = peer.store();
    carry_owner_stop_closure(
        &store, &READERS, &mut scope, current, next, reopened, evidence,
    )
    .await
}

/// A peer that holds these Agents.
async fn agents(rows: Vec<Document>) -> Peer {
    Peer::start(move |command| match command.get_str("find") {
        Ok("agents") => found(command, rows.clone()),
        _ => None,
    })
    .await
}

fn refused(result: Result<(), ApplyError>) -> bool {
    matches!(result, Err(ApplyError::Domain(SandboxStoreError::Conflict)))
}

type Evidence = for<'a, 'b> fn(&'b mut ReviveClosureEvidence<'a>);

#[tokio::test]
async fn a_revive_carries_closures_only_after_its_own_pause() {
    let case = closed();
    let peer = agents(vec![case.row.clone()]).await;
    let none = BTreeSet::new();
    let changes: [(&str, Evidence); 8] = [
        ("another predecessor", |evidence| {
            evidence.predecessor = evidence.revive
        }),
        ("no later operation", |evidence| {
            evidence.revive = evidence.predecessor
        }),
        ("dispatch", |evidence| evidence.dispatch = "short"),
        ("receipt", |evidence| evidence.receipt = ""),
        ("start", |evidence| evidence.generation = 3),
        ("later start", |evidence| evidence.generation = 5),
        ("boot", |evidence| evidence.boot = "first"),
        ("Home", |evidence| evidence.home = "other"),
    ];
    for (name, change) in changes {
        assert!(refused(carry(&peer, &case, &none, change).await), "{name}");
        assert!(peer.sent().is_empty(), "{name}: nothing is read");
    }
    let mut gone = closed();
    gone.revived.parent.runtime = None;
    assert!(refused(carry(&peer, &gone, &none, |_| ()).await));
    assert!(peer.sent().is_empty());

    carry(&peer, &case, &none, |_| ()).await.unwrap();
    let sent = peer.sent();
    let filter = doc! {
        "sandbox_id": "sbx_receiver", "owner": "owner", "status": "stopped",
        "$or": [
            {OWNER_STOP_ACKNOWLEDGEMENT: {"$exists": true}},
            {ROLLBACK_STOP_FINALITY: {"$exists": true}},
        ],
    };
    assert_eq!(sent[0].get_str("find").unwrap(), "agents");
    let filter = sent_filter("agents", &filter);
    assert_eq!(sent[0].get_document("filter").unwrap(), &filter);
    assert_eq!(sent[0].get_document("sort").unwrap(), &doc! {"_id": 1});
    assert_eq!(sent.len(), 2);
}

/// The only write that was sent: its filter and its change.
fn written(sent: &[Document]) -> Option<(Document, Document)> {
    let mut writes = sent.iter().filter(|command| command.contains_key("update"));
    let write = writes.next()?;
    assert!(writes.next().is_none(), "one write is sent");
    assert_eq!(write.get_str("update").unwrap(), "agents");
    let update = write.get_array("updates").unwrap()[0]
        .as_document()
        .unwrap();
    let part = |key| update.get_document(key).unwrap().clone();
    Some((part("q"), part("u")))
}

#[tokio::test]
async fn a_revive_carries_each_closed_slot() {
    let none = BTreeSet::new();
    let (parent, first) = (paused().parent, binding(3, "first", "before"));
    // An older Stop that the Revive before this one had already carried to the paused runtime.
    let (before, zero) = (paused_at(2, "zero"), binding(2, "zero", "before"));
    let after = revived_as(before.clone(), "first");
    let (agent, mut carried) = stopped(rolled_back(), &parent, 2, "zero");
    let stop = stop_of(&agent, &carried);
    carried.insert(FIELD, closure((&agent, &stop), &zero, &before, &after));
    let slots = [
        (
            "rollback",
            stopped(rolled_back(), &parent, 3, "first"),
            &first,
            ROLLBACK_STOP_FINALITY,
        ),
        (
            "acknowledged",
            stopped(acknowledged(), &parent, 3, "first"),
            &first,
            OWNER_STOP_ACKNOWLEDGEMENT,
        ),
        (
            "carried before",
            (agent, carried),
            &zero,
            ROLLBACK_STOP_FINALITY,
        ),
    ];
    for (name, (agent, row), bound, proof) in slots {
        let mut case = closed();
        (case.stop, case.agent) = (stop_of(&agent, &row), agent);
        let peer = agents(vec![row.clone()]).await;
        carry(&peer, &case, &none, |_| ()).await.unwrap();
        let (filter, change) = written(&peer.sent()).expect(name);
        let expected = doc! {
            "_id": case.agent.id.as_str(), "revision": 9_i64, "status": "stopped",
            proof: row.get(proof).unwrap().clone(),
        };
        assert_eq!(filter, sent_filter("agents", &expected), "{name}");
        let own = (&case.agent, &case.stop);
        let expected = closure(own, bound, &case.paused, &case.revived);
        assert_eq!(change, doc! {"$set": {FIELD: expected}}, "{name}");
    }

    // Every other slot is left alone.
    let case = closed();
    let own = |generation, boot| stopped(rolled_back(), &parent, generation, boot).1;
    let changed = |change: fn(&mut Agent)| {
        let (mut agent, mut row) = stopped(rolled_back(), &parent, 3, "first");
        change(&mut agent);
        row.insert("record", bson(&agent));
        row
    };
    let mut unproved = own(3, "first");
    set(&mut unproved, ROLLBACK_STOP_FINALITY, "malformed");
    let mut absent = own(3, "first");
    absent.remove(ROLLBACK_STOP_FINALITY);
    let others = [
        ("another start", own(2, "zero")),
        ("another boot", own(3, "other")),
        ("unreadable Stop", unproved),
        ("no Stop", absent),
        ("another reason", changed(|agent| agent.stop_reason = None)),
        (
            "no incarnation",
            changed(|agent| agent.conversation.runtime_generation = None),
        ),
        (
            "no numbered incarnation",
            changed(|agent| agent.conversation.runtime_generation = Some(0)),
        ),
    ];
    for (name, row) in others {
        let peer = agents(vec![row]).await;
        carry(&peer, &case, &none, |_| ()).await.unwrap();
        assert_eq!(written(&peer.sent()), None, "{name}");
    }
    let peer = agents(vec![case.row.clone()]).await;
    let reopened = BTreeSet::from([case.agent.id.clone()]);
    carry(&peer, &case, &reopened, |_| ()).await.unwrap();
    assert_eq!(written(&peer.sent()), None, "the slot opens again");

    // A row that changed since the read, and rows that cannot be read, end the Revive.
    let row = case.row.clone();
    let changed = Peer::start(move |command| match command.get_str("find") {
        Ok("agents") => found(command, vec![row.clone()]),
        _ if command.contains_key("update") => Some(doc! {"ok": 1, "n": 0, "nModified": 0}),
        _ => None,
    })
    .await;
    assert!(refused(carry(&changed, &case, &none, |_| ()).await));
    let mut damaged = case.row.clone();
    damaged.insert(FIELD, "malformed");
    for row in [
        damaged,
        doc! {"_id": "agt", "op_lease": {"op_fence": 1_i64}},
    ] {
        let peer = agents(vec![row]).await;
        let failed = carry(&peer, &case, &none, |_| ()).await;
        assert!(matches!(
            failed,
            Err(ApplyError::Domain(SandboxStoreError::Corrupt(_)))
        ));
        assert_eq!(written(&peer.sent()), None);
    }
}

#[tokio::test]
async fn a_failed_page_read_keeps_its_category() {
    let (case, none) = (closed(), BTreeSet::new());
    let silent = Peer::start(|command| {
        command
            .contains_key("find")
            .then(|| doc! {"ok": 0, "code": 8000, "errmsg": "no answer"})
    })
    .await;
    let failed = carry(&silent, &case, &none, |_| ()).await;
    assert!(matches!(failed, Err(ApplyError::Driver(_))));
    let peer = agents(
        (0..256)
            .map(|id| doc! {"_id": format!("agt_{id:03}")})
            .collect(),
    )
    .await;
    let failed = carry(&peer, &case, &none, |_| ()).await;
    let expected = "too many Agents for a retained Sandbox operation";
    assert!(
        matches!(&failed, Err(ApplyError::Domain(SandboxStoreError::Corrupt(text))) if text == expected)
    );
}

#[tokio::test]
async fn a_revive_carries_only_its_sandbox_and_owner() {
    let case = closed();
    let none = BTreeSet::new();
    let peer = agents(vec![case.row.clone()]).await;
    carry(&peer, &case, &none, |_| ()).await.unwrap();
    assert!(written(&peer.sent()).is_some());
    for (field, value) in [("sandbox_id", "sbx_foreign"), ("owner", "foreign")] {
        // The peer returns a row with the correct lookup coordinates but a foreign record.
        let mut row = case.row.clone();
        set(&mut row, &format!("record.{field}"), value);
        let peer = agents(vec![row]).await;
        carry(&peer, &case, &none, |_| ()).await.unwrap();
        assert_eq!(written(&peer.sent()), None, "{field}");
    }
}
