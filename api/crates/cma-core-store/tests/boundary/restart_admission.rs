//! The admission of a Restart with real Agents and stored receipts: its caller, its lease, its write and the answer to a repeated request.
use super::{
    control_parents::READERS as LINEAGE,
    history_log::HistoryLog,
    mongo_peer::{found, Peer},
    restart_plan::{ended, later_runtime, owner_stop, rollback_stop, Case},
};
use cma_core_store::{
    agent_control_lineage::snapshot::ControlSnapshot,
    agent_control_receipt::STOP_RECEIPT_FIELD,
    agent_control_transaction::{
        restart_admission::{
            accept_caller, admission_capacity, admission_identity, admission_write, custody,
            keep_command_order, read_back, replayed, require_room, settle_admission,
            source_to_repair, AdmissionWrite, ReceiptReaders, RestartCustody,
        },
        successor_fence, ApplyError, CONTROL_UNCLAIMED,
    },
    agent_log_segments::writer_plan::capacity::AppendCapacity,
    agent_restart_dispatch::{ACTIVE_RESTART_RELAY_PREDECESSOR, ACTIVE_RESTART_STREAM},
    agent_restart_predecessor::ACTIVE_RESTART_FIELD,
    agent_restart_work::encode_acceptance,
    agent_stop_evidence::{OWNER_STOP_ACKNOWLEDGEMENT, ROLLBACK_STOP_FINALITY},
    agent_stop_runtime::FIELD,
    workspaces::workspace_document,
    worktrees::worktree_document,
};
use layer2_core::{
    operation::OperationClaim,
    sandbox::{
        lifecycle::{ActiveOpLease, MajorOpKind},
        store::{AgentControlStoreError, AgentRestartAcceptance},
        Agent, AgentStatus,
    },
    Authorization, SubjectId,
};
use mongodb::bson::{deserialize_from_bson, doc, serialize_to_bson, Bson, Document, Timestamp};
use std::time::{Duration, SystemTime};

const TIME: Timestamp = Timestamp {
    time: 90,
    increment: 4,
};
pub(super) const RECEIPTS: ReceiptReaders = ReceiptReaders {
    settled: |_| Ok(None),
    proves: |_, _| true,
};

/// An admission as it is written.
struct Admitted {
    next: Agent,
    acceptance: AgentRestartAcceptance,
    custody: RestartCustody,
    write: AdmissionWrite,
}

fn admit(case: &Case, repaired: bool) -> Result<Admitted, ApplyError> {
    let (mut next, acceptance, _) = case.planned(None).unwrap();
    let custody = custody(&case.current.row, &acceptance, &mut next)?;
    let current = &case.current;
    let write = admission_write(current, &custody, &next, &acceptance, repaired, &RECEIPTS)?;
    Ok(Admitted {
        next,
        acceptance,
        custody,
        write,
    })
}

impl Admitted {
    fn lease(&self) -> ActiveOpLease {
        deserialize_from_bson(self.write.update.fields["op_lease"].clone()).unwrap()
    }

    /// The Agent and its row after this write.
    fn stored(&self, case: Case) -> ControlSnapshot {
        let mut current = case.current;
        current.row.extend(self.write.update.fields.clone());
        current.agent = self.next.clone();
        current
    }
}

/// What the admission itself requires of the row, beside the guard of every lifecycle write.
fn required(filter: &Document) -> &Document {
    let conditions = filter.get_array("$and").unwrap();
    conditions.last().unwrap().as_document().unwrap()
}

fn domain<T>(result: Result<T, ApplyError>) -> AgentControlStoreError {
    match result.err().expect("the admission is accepted") {
        ApplyError::Domain(error) => error,
        ApplyError::Driver(error) => panic!("{error}"),
    }
}

fn corrupt(error: AgentControlStoreError) -> String {
    match error {
        AgentControlStoreError::Corrupt(detail) => detail,
        other => panic!("{other:?}"),
    }
}

fn claim(subject: &str, operation: &str, key: &str) -> OperationClaim {
    OperationClaim::new(
        SubjectId::new(subject),
        operation,
        key,
        [1; 32],
        SystemTime::UNIX_EPOCH,
        Duration::ZERO,
    )
}

#[test]
fn only_the_owner_with_an_own_claim_restarts() {
    let case = owner_stop();
    accept_caller(&case.request).unwrap();
    let own = "agent:owner-restart:agt_fixture";
    let mut refused = Vec::new();
    let mut with = |name, change: &dyn Fn(&mut Case)| {
        let mut other = owner_stop();
        change(&mut other);
        refused.push((name, accept_caller(&other.request)));
    };
    with("owner", &|case| {
        case.request.target.owner = SubjectId::new("other")
    });
    with("capability", &|case| {
        case.request.caller.authorization = Authorization::new([]);
    });
    with("claimant", &|case| {
        case.request.claim = claim("other", own, "restart-key")
    });
    with("operation", &|case| {
        case.request.claim = claim("owner", "agent:owner-stop:agt_fixture", "restart-key");
    });
    with("key", &|case| case.request.claim = claim("owner", own, ""));
    for (name, answer) in refused {
        assert!(
            matches!(answer, Err(AgentControlStoreError::NotFound)),
            "{name}"
        );
    }
}

#[test]
fn an_admission_writes_every_record_of_the_restart() {
    let case = owner_stop();
    let admitted = admit(&case, false).unwrap();
    let ended: ActiveOpLease = deserialize_from_bson(case.current.row["op_lease"].clone()).unwrap();
    let lease = admitted.lease();
    assert_eq!(lease.op_kind, MajorOpKind::RestartAgent);
    assert_eq!(lease.op_id, admitted.acceptance.operation_id);
    assert_eq!(lease.owner_member, CONTROL_UNCLAIMED);
    assert_eq!(lease.lease_until_ms, 0);
    assert!(lease.op_fence > ended.op_fence);
    assert_eq!(admitted.next.work.next_fence, lease.op_fence + 1);

    let AdmissionWrite { update, proof } = &admitted.write;
    let acknowledged = &case.current.row[OWNER_STOP_ACKNOWLEDGEMENT];
    assert_eq!(proof, &doc! {OWNER_STOP_ACKNOWLEDGEMENT: acknowledged});
    let filter = required(&update.filter);
    assert_eq!(filter["op_lease"], case.current.row["op_lease"]);
    assert_eq!(&filter[OWNER_STOP_ACKNOWLEDGEMENT], acknowledged);
    assert_eq!(filter["revision"], Bson::Int64(9));
    for absent in [
        ACTIVE_RESTART_FIELD,
        "channel_reuse_cleanup_execution",
        "channel_history_seal",
    ] {
        assert_eq!(filter[absent], doc! {"$exists": false}.into(), "{absent}");
    }
    let sequence = i64::try_from(case.current.agent.conversation.last_seq).unwrap();
    for field in ["last_seq", "record.conversation.last_seq"] {
        assert_eq!(filter[field], Bson::Int64(sequence), "{field}");
    }
    assert!(!filter.contains_key(FIELD) && !update.fields.contains_key(FIELD));
    let accepted = serialize_to_bson(&admitted.acceptance).unwrap();
    assert_eq!(update.fields[ACTIVE_RESTART_FIELD], accepted);
    assert_eq!(update.fields[ACTIVE_RESTART_STREAM], Bson::Null);
    assert!(update.fields.contains_key(ACTIVE_RESTART_RELAY_PREDECESSOR));
    assert_eq!(update.fields["status"], Bson::from("restarting"));
}

#[test]
fn an_admission_names_the_proof_of_the_ended_operation() {
    let case = rollback_stop();
    let proof = admit(&case, false).unwrap().write.proof;
    let finality = &case.current.row[ROLLBACK_STOP_FINALITY];
    assert_eq!(proof, doc! {ROLLBACK_STOP_FINALITY: finality});
    for (mut case, field) in [
        (owner_stop(), OWNER_STOP_ACKNOWLEDGEMENT),
        (rollback_stop(), ROLLBACK_STOP_FINALITY),
    ] {
        case.current.row.remove(field);
        let refused = domain(admit(&case, false));
        assert!(matches!(
            refused,
            AgentControlStoreError::RestartEvidenceRequired
        ));
    }
    let mut started = owner_stop();
    let lease = started.current.row.get_document_mut("op_lease").unwrap();
    lease.insert("op_kind", "start_agent");
    let refused = domain(admit(&started, false));
    assert!(matches!(refused, AgentControlStoreError::Conflict));
}

#[test]
fn an_admission_stores_or_requires_the_record_of_a_later_runtime() {
    let case = later_runtime();
    let record = &case.current.row[FIELD];
    for repaired in [true, false] {
        let update = admit(&case, repaired).unwrap().write.update;
        let stored = update.fields.get(FIELD);
        let required = update.filter.get(FIELD);
        assert_eq!(stored, repaired.then_some(record));
        assert_eq!(required, (!repaired).then_some(record));
    }
    let mut without = later_runtime();
    without.current.row.remove(FIELD);
    for repaired in [true, false] {
        let refused = domain(admit(&without, repaired));
        assert!(matches!(
            refused,
            AgentControlStoreError::RestartEvidenceRequired
        ));
    }
}

#[test]
fn only_a_later_runtime_is_repaired() {
    let case = later_runtime();
    let source = case.request.observed_process.as_ref();
    assert_eq!(source_to_repair(&case.request), source);
    let mut case = owner_stop();
    assert_eq!(source_to_repair(&case.request), None);
    case.request.observed_process = None;
    assert_eq!(source_to_repair(&case.request), None);
}

#[test]
fn a_restart_needs_a_lease_a_time_and_a_fence() {
    let case = owner_stop();
    let (next, acceptance, _) = case.planned(None).unwrap();
    let refused = |row: &Document, acceptance: &AgentRestartAcceptance, next: &Agent| {
        domain(custody(row, acceptance, &mut next.clone()))
    };
    custody(&case.current.row, &acceptance, &mut next.clone()).unwrap();
    let mut row = case.current.row.clone();
    row.insert("op_lease", "unreadable");
    corrupt(refused(&row, &acceptance, &next));
    row.remove("op_lease");
    let missing = refused(&row, &acceptance, &next);
    let mut untimed = acceptance.clone();
    untimed.accepted_at = "later".into();
    let untimed = refused(&case.current.row, &untimed, &next);
    let mut spent = case.current.row.clone();
    let lease = spent.get_document_mut("op_lease").unwrap();
    lease.insert("op_fence", i64::MAX);
    let spent = refused(&spent, &acceptance, &next);
    for refused in [missing, untimed, spent] {
        assert!(matches!(refused, AgentControlStoreError::Conflict));
    }
}

#[test]
fn a_successor_goes_above_the_fence_that_was_reserved_for_it() {
    let lease = |kind| {
        let row = owner_stop().current.row;
        let mut lease: ActiveOpLease = deserialize_from_bson(row["op_lease"].clone()).unwrap();
        (lease.op_id, lease.op_kind, lease.op_fence) = ("ended".into(), kind, 20);
        lease
    };
    let reserved =
        |operation: &str, fence: i64| doc! {"operation_id": operation, "authority_fence": fence};
    let (start, restart) = (MajorOpKind::StartAgent, MajorOpKind::RestartAgent);
    let (purge, rollback) = ("startup_purge_reservation", "restart_rollback_reservation");
    let finished = doc! {"reservation": reserved("ended", 50)};
    for (kind, row, fence) in [
        (start, doc! {}, 21),
        (start, doc! {purge: reserved("ended", 30)}, 31),
        (start, doc! {purge: reserved("ended", 10)}, 21),
        (start, doc! {purge: reserved("other", 30)}, 21),
        (start, doc! {rollback: reserved("ended", 40)}, 21),
        (restart, doc! {rollback: reserved("ended", 40)}, 41),
        (
            restart,
            doc! {"agent_restart_rollback_finality": finished.clone()},
            51,
        ),
        (
            restart,
            doc! {rollback: reserved("ended", 40), "agent_restart_rollback_finality": finished},
            41,
        ),
        (
            MajorOpKind::StopAgent,
            doc! {purge: reserved("ended", 30), rollback: reserved("ended", 40)},
            21,
        ),
    ] {
        assert_eq!(
            successor_fence(&row, &lease(kind), 21).unwrap(),
            fence,
            "{row}"
        );
    }
}

#[test]
fn a_reservation_is_read_by_its_own_types() {
    let row = owner_stop().current.row;
    let mut lease: ActiveOpLease = deserialize_from_bson(row["op_lease"].clone()).unwrap();
    (lease.op_id, lease.op_kind) = ("ended".into(), MajorOpKind::StartAgent);
    for reservation in [
        Bson::from("text"),
        Bson::Null,
        doc! {"operation_id": "ended"}.into(),
        doc! {"operation_id": "ended", "authority_fence": 30_i32}.into(),
        doc! {"operation_id": "ended", "authority_fence": 0_i64}.into(),
        doc! {"operation_id": "ended", "authority_fence": -3_i64}.into(),
        doc! {"operation_id": "ended", "authority_fence": i64::MAX}.into(),
    ] {
        let row = doc! {"startup_purge_reservation": reservation};
        let refused = domain(successor_fence(&row, &lease, 21));
        assert!(matches!(refused, AgentControlStoreError::Conflict), "{row}");
    }
    let unnamed =
        doc! {"startup_purge_reservation": {"operation_id": 7, "authority_fence": 30_i64}};
    assert_eq!(successor_fence(&unnamed, &lease, 21).unwrap(), 21);
}

#[test]
fn the_command_order_never_falls() {
    let current = owner_stop().current.agent;
    let kept = |recorded, stored| {
        let (mut before, mut next) = (current.clone(), current.clone());
        before.work.pre_restart_command_order = recorded;
        keep_command_order(&before, stored, &mut next).map(|()| next.work.pre_restart_command_order)
    };
    for (recorded, stored) in [
        (None, None),
        (None, Some(4)),
        (Some(4), Some(4)),
        (Some(4), Some(5)),
    ] {
        assert_eq!(kept(recorded, stored).unwrap(), stored);
    }
    for stored in [None, Some(3)] {
        let detail = corrupt(domain(kept(Some(4), stored)));
        assert_eq!(detail, "Agent command order regressed before restart");
    }
}

#[test]
fn a_full_workspace_names_its_agents() {
    require_room(4, 5).unwrap();
    for (found, named) in [(5, 5), (6, 6), (255, 255), (256, 255), (u64::MAX, 255)] {
        let refused = domain(require_room(found, 5));
        let AgentControlStoreError::LimitReached { limit, live } = refused else {
            panic!("another refusal");
        };
        assert_eq!((limit, live), (5, named));
    }
}

#[test]
fn only_entries_use_the_room_of_a_stop() {
    assert!(matches!(admission_capacity(&[]), AppendCapacity::Normal));
    let (_, _, logs) = owner_stop().planned(None).unwrap();
    assert!(logs.is_empty());
    let capacity = admission_capacity(&ended(3));
    assert!(matches!(capacity, AppendCapacity::StopOrFailure));
}

#[test]
fn a_restart_is_published_under_its_operation() {
    let case = owner_stop();
    let acceptance = admit(&case, false).unwrap().acceptance;
    let identity = admission_identity(&case.request.claim, &acceptance);
    assert_eq!(identity.key, acceptance.operation_id);
    assert_eq!(identity.fingerprint.bytes, [1; 32]);
    assert_eq!(identity.appended_at, acceptance.accepted_at);
}

/// The receipt of an admission, and the Agent after it.
pub(super) fn repeated() -> (
    OperationClaim,
    Document,
    ControlSnapshot,
    AgentRestartAcceptance,
) {
    let case = owner_stop();
    let admitted = admit(&case, false).unwrap();
    let claim = case.request.claim.clone();
    let receipt = encode_acceptance(&claim, &admitted.acceptance).unwrap();
    let stored = admitted.stored(case);
    (claim, receipt, stored, admitted.acceptance)
}

#[test]
fn only_a_restarting_agent_wakes_its_sandbox() {
    let (claim, receipt, mut stored, acceptance) = repeated();
    let (answer, wake) = replayed(&claim, &receipt, &stored).unwrap();
    assert_eq!(answer, acceptance);
    assert_eq!(wake.as_ref(), Some(&stored.agent.sandbox_id));
    stored.agent.revision += 1;
    stored.agent.status = AgentStatus::Ready;
    let (answer, wake) = replayed(&claim, &receipt, &stored).unwrap();
    assert!(answer == acceptance && wake.is_none());
}

#[test]
fn a_repeated_request_answers_only_for_its_own_agent() {
    let (claim, receipt, stored, _) = repeated();
    let text = "restart acceptance does not match the Agent";
    let mut earlier = stored;
    earlier.agent.revision -= 1;
    assert_eq!(
        corrupt(replayed(&claim, &receipt, &earlier).unwrap_err()),
        text
    );
}

#[test]
fn a_repeated_request_names_its_own_stop() {
    let text = "restart source does not match the Agent";
    let changes: [fn(&mut Agent); 2] = [
        |agent| agent.workspace_id.0.push('x'),
        |agent| agent.sandbox_id.0.push('x'),
    ];
    for change in changes {
        let (claim, receipt, mut stored, _) = repeated();
        change(&mut stored.agent);
        assert_eq!(
            corrupt(replayed(&claim, &receipt, &stored).unwrap_err()),
            text
        );
    }
}

#[test]
fn a_repeated_request_answers_only_for_its_own_schedule() {
    let text = "restart acceptance does not match the scheduled work";
    for field in [ACTIVE_RESTART_FIELD, "op_lease"] {
        for value in [None, Some("unreadable")] {
            let (claim, receipt, mut stored, _) = repeated();
            match value {
                None => stored.row.remove(field),
                Some(value) => stored.row.insert(field, value),
            };
            let refused = replayed(&claim, &receipt, &stored).unwrap_err();
            assert_eq!(corrupt(refused), text, "{field}");
            // After a later change of the Agent its old schedule is no longer there.
            stored.agent.revision += 1;
            replayed(&claim, &receipt, &stored).unwrap();
        }
    }
}

fn step(command: &Document) -> String {
    let (name, rows) = command.iter().next().unwrap();
    rows.as_str()
        .map_or_else(|| name.clone(), |rows| format!("{name} {rows}"))
}

#[tokio::test]
async fn a_replaced_restart_stores_no_acceptance() {
    for matched in [1, 0] {
        let case = owner_stop();
        let admitted = admit(&case, false).unwrap();
        let peer = Peer::start(move |command| {
            if command.contains_key("find") {
                return found(command, vec![]);
            }
            let updates = command.contains_key("update");
            updates.then(|| doc! {"ok": 1, "n": matched, "nModified": matched})
        })
        .await;
        let (log, core) = (HistoryLog::new(&peer, Ok(vec![])), peer.store());
        let mut session = peer.client.start_session().await.unwrap();
        let settled = settle_admission(
            (log.logs(), &core),
            &case.request,
            (&admitted.custody, admitted.write.proof.clone()),
            (&admitted.next, &admitted.acceptance),
            &mut session,
        )
        .await;
        let sent = peer.sent();
        let steps: Vec<_> = sent.iter().map(step).collect();
        let update = sent[0].get_array("updates").unwrap()[0]
            .as_document()
            .unwrap();
        let filter = update.get_document("q").unwrap().to_string();
        for named in [
            &admitted.acceptance.operation_id,
            OWNER_STOP_ACKNOWLEDGEMENT,
            "restarting",
        ] {
            assert!(filter.contains(named), "{named}: {filter}");
        }
        let removed = update
            .get_document("u")
            .unwrap()
            .get_document("$unset")
            .unwrap();
        for field in [
            STOP_RECEIPT_FIELD,
            OWNER_STOP_ACKNOWLEDGEMENT,
            ROLLBACK_STOP_FINALITY,
        ] {
            assert!(removed.contains_key(field), "{field}");
        }
        assert_eq!(steps[0], "update agents");
        if matched == 1 {
            settled.unwrap();
            assert_eq!(steps.len(), 2);
            assert!(steps[1].starts_with("insert "), "{steps:?}");
        } else {
            assert!(matches!(domain(settled), AgentControlStoreError::Conflict));
            // The row is read once more to tell an old writer from a changed Agent.
            assert_eq!(steps[1..], ["find agents"]);
        }
    }
}

type Answer =
    Result<(AgentRestartAcceptance, Option<layer2_core::SandboxId>), AgentControlStoreError>;

/// The stored rows of an Agent and its parents.
pub(super) fn lineage(stored: &ControlSnapshot) -> [(&'static str, Document); 4] {
    let record = |row: &Document, record: Bson| {
        let mut row = row.clone();
        row.insert("record", record);
        row
    };
    let (agent, sandbox) = (&stored.agent, &stored.sandbox);
    [
        (
            "agents",
            record(&stored.row, serialize_to_bson(agent).unwrap()),
        ),
        ("worktrees", worktree_document(&stored.worktree).unwrap()),
        ("workspaces", workspace_document(&stored.workspace).unwrap()),
        (
            "sandboxes",
            record(&doc! {}, serialize_to_bson(sandbox).unwrap()),
        ),
    ]
}

/// Look for an admission after a commit without an answer.
async fn looked_up(
    receipt: Option<Document>,
    proposed: &AgentRestartAcceptance,
    failed: Option<&'static str>,
) -> (Answer, Vec<Document>) {
    let (_, _, stored, _) = repeated();
    let request = owner_stop().request;
    let rows = lineage(&stored);
    let peer = Peer::start(move |command| {
        let name = command.get_str("find").ok()?;
        if failed == Some(name) {
            return Some(doc! {"ok": 0, "code": 13, "errmsg": "no read"});
        }
        let row = rows.iter().find(|(parent, _)| *parent == name);
        let row = row.map(|(_, row)| row).or(receipt.as_ref());
        found(command, row.into_iter().cloned().collect())
    })
    .await;
    let (log, core) = (HistoryLog::new(&peer, Ok(vec![])), peer.store());
    let answer = read_back((log.logs(), &core), LINEAGE, &request, proposed, None, TIME).await;
    (answer, peer.sent())
}

#[tokio::test]
async fn an_unconfirmed_admission_is_read_at_its_own_time() {
    let (claim, receipt, stored, acceptance) = repeated();
    let (answer, sent) = looked_up(Some(receipt), &acceptance, None).await;
    let (recorded, wake) = answer.unwrap();
    assert!(recorded == acceptance && wake == Some(stored.agent.sandbox_id));
    let steps: Vec<_> = sent.iter().map(step).collect();
    assert_eq!(steps.len(), 5);
    assert_eq!(steps[0], "find agents");
    for command in &sent {
        let concern = command.get_document("readConcern").unwrap();
        assert_eq!(concern.get_str("level").unwrap(), "snapshot");
        assert_eq!(concern.get_timestamp("atClusterTime").unwrap(), TIME);
    }
    let unavailable = |answer: Answer| match answer {
        Err(AgentControlStoreError::Unavailable(detail)) => detail,
        other => panic!("{other:?}"),
    };
    let detail = unavailable(looked_up(None, &acceptance, None).await.0);
    assert!(
        detail.contains("original restart acceptance is absent"),
        "{detail}"
    );
    let mut other = acceptance;
    other.accepted_at = "2027-01-01T00:00:09Z".into();
    let receipt = encode_acceptance(&claim, &other).unwrap();
    let (_, _, _, proposed) = repeated();
    let differs = looked_up(Some(receipt), &proposed, None).await.0;
    assert!(differs.is_err());
}

#[tokio::test]
async fn a_failed_read_back_keeps_its_cause() {
    let (_, receipt, _, acceptance) = repeated();
    for read in ["agents", "sandboxes"] {
        let (answer, _) = looked_up(Some(receipt.clone()), &acceptance, Some(read)).await;
        let Err(AgentControlStoreError::Unavailable(detail)) = answer else {
            panic!("the failed read is lost");
        };
        assert!(detail.contains("no read"), "{detail}");
    }
}
