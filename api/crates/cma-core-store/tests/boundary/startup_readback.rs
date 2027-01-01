//! The receipt of a started Agent proves a publication only with every row that it wrote.
use super::{
    agent_startup_projection::StartedStore,
    command_row_authority::command,
    mongo_peer::{found, Peer},
    startup_parents::{read_sandbox, rows},
    startup_ready::{claim, proof, ready, AT},
};
use cma_core_store::{
    agent_log_codec::log_document,
    agent_log_segments::{startup_failure::claim::StartupCommandWitness, TransactionLogError},
    agent_worker_transaction::{
        startup_readback::{rules::*, *},
        startup_ready::{startup_event, READY_RECEIPT},
    },
    guarded::GuardedWriteError,
    sandbox_storage::{agent_records::agent_document, event_records::event_document},
    worktrees::worktree_document,
};
use cma_kit_mongo::record_bson;
use cma_sandbox_domain::status::{AgentStatus, WorktreeStatus};
use futures_util::future::BoxFuture;
use layer2_core::{
    ids::AgentId,
    sandbox::{
        agent_io::AdmissionReceipt,
        lifecycle::ActiveOpLease,
        store::{AgentStartupClaim, AgentStartupPublication as Answer, SandboxStoreError},
        Agent, SandboxEvent,
    },
};
use mongodb::{
    bson::{deserialize_from_bson, doc, Bson, Document},
    ClientSession,
};

/// The first command of an Agent as the row of the test names it.
pub(super) const EVIDENCE: &str = "first_command_fixture";
const RELEASED: &str = "released_fixture";

pub(super) fn first_command<'a>(
    _: &'a StartedStore,
    row: &'a Document,
    _: &'a Agent,
    _: &'a mut ClientSession,
) -> BoxFuture<'a, Result<StartupCommandWitness, GuardedWriteError>> {
    let answer = match row.get(EVIDENCE) {
        Some(Bson::String(text)) if text == "driver" => {
            Err(mongodb::error::Error::custom("no command").into())
        }
        Some(Bson::String(text)) => Err(GuardedWriteError::Invalid(text.clone())),
        evidence => {
            let receipt = evidence.cloned().map(deserialize_from_bson);
            Ok(StartupCommandWitness {
                receipt: receipt.transpose().unwrap(),
                hold: row.get_str("hold_fixture").ok().map(Into::into),
                pending: row.get_bool("pending_fixture").unwrap_or(false),
            })
        }
    };
    Box::pin(async { answer })
}

fn released<'a>(
    _: &'a StartedStore,
    (agent, lease): (&'a Agent, &'a ActiveOpLease),
    _: &'a AdmissionReceipt,
    operation: &'a Document,
    _: &'a mut ClientSession,
) -> BoxFuture<'a, Result<bool, GuardedWriteError>> {
    assert_eq!(operation.get_str("op_id").unwrap(), lease.op_id);
    let answer = agent.title.as_deref() == Some(RELEASED);
    Box::pin(async move { Ok(answer) })
}

pub(super) const READBACK: ReadbackSteps<StartedStore> = ReadbackSteps {
    read_sandbox,
    first_command,
    released,
};

/// The rows of a server, each with its collection.
pub(super) type Stored = Vec<(&'static str, Document)>;

/// Answer every read by the identity that it names.
pub(super) async fn serve(rows: Stored) -> Peer {
    Peer::start(move |command| {
        let name = command.get_str("find").ok()?;
        let id = command.get_document("filter").unwrap().get("_id");
        let rows = rows
            .iter()
            .filter(|(rows, row)| *rows == name && row.get("_id") == id);
        found(command, rows.map(|(_, row)| row.clone()).collect())
    })
    .await
}

/// A committed publication: its Agent, its row and every other row that it wrote.
pub(super) fn published(claim: &AgentStartupClaim) -> (Agent, Document, Stored) {
    let ready = ready(claim);
    let event = SandboxEvent {
        sandbox_id: claim.agent.sandbox_id.clone(),
        seq: 7,
        appended_at: AT.into(),
        kind: startup_event(&ready.next),
    };
    let mut row = agent_document(&ready.next).unwrap();
    let mut receipt = ready.receipt;
    receipt.insert("sandbox_event", record_bson(&event).unwrap());
    row.extend(doc! {
        (READY_RECEIPT): receipt, "runtime_attachment": ready.attachment,
        "op_lease": {"op_fence": i64::try_from(claim.lease.op_fence).unwrap()},
    });
    let mut stored = rows(claim).0;
    stored.retain(|(name, _)| *name != "worktrees");
    stored.push(("worktrees", worktree_document(&ready.tree).unwrap()));
    stored.push(("sandbox_events", event_document(&event).unwrap()));
    stored.extend(
        ready
            .logs
            .iter()
            .map(|entry| ("agent_log", log_document(entry).unwrap())),
    );
    (ready.next, row, stored)
}

async fn answered(
    claim: &AgentStartupClaim,
    (current, row): (&Agent, &Document),
    mut stored: Stored,
) -> (Result<Answer, GuardedWriteError>, Vec<String>) {
    stored.push(("agents", row.clone()));
    let peer = serve(stored).await;
    let store = StartedStore::on(peer.client.clone());
    let mut session = peer.client.start_session().await.unwrap();
    let core = peer.store();
    let source = (store.logs(), &READBACK);
    let answer = core
        .read_startup_receipt(source, claim, &proof(claim), (row, current), &mut session)
        .await;
    let sent = peer.sent();
    let reads = sent.iter().filter_map(|sent| sent.get_str("find").ok());
    (answer, reads.map(Into::into).collect())
}

/// Change one field of the receipt.
fn with(row: &Document, field: &str, value: Option<Bson>) -> Document {
    let mut row = row.clone();
    let receipt = row.get_document_mut(READY_RECEIPT).unwrap();
    match value {
        Some(value) => receipt.insert(field, value),
        None => receipt.remove(field),
    };
    row
}

#[tokio::test]
async fn a_whole_receipt_is_a_replay() {
    let claim = claim();
    let (current, row, stored) = published(&claim);
    let (answer, reads) = answered(&claim, (&current, &row), stored.clone()).await;
    assert_eq!(answer.unwrap(), Answer::Replayed);
    let order = [
        "sandboxes",
        "workspaces",
        "worktrees",
        "sandbox_events",
        "agents",
        "agent_log",
        "agent_log",
    ];
    assert_eq!(reads, order);

    // An Agent without a receipt proves nothing and reads nothing.
    let mut bare = row.clone();
    bare.remove(READY_RECEIPT);
    let (answer, reads) = answered(&claim, (&current, &bare), stored.clone()).await;
    assert_eq!(answer.unwrap(), Answer::Unresolved);
    assert!(reads.is_empty());

    // Every row that the publication wrote must be there.
    for missing in 0..stored.len() {
        let mut stored = stored.clone();
        let (name, _) = stored.remove(missing);
        let (answer, _) = answered(&claim, (&current, &row), stored).await;
        assert_eq!(answer.unwrap(), Answer::Unresolved, "{name} {missing}");
    }
}

#[tokio::test]
async fn a_receipt_of_another_claim_supersedes_this_one() {
    let claim = claim();
    let (current, row, stored) = published(&claim);
    for field in [
        "operation_id",
        "originating_fence",
        "owner_member",
        "receiver_epoch",
        "agent_created_at",
        "open_request_sha256",
        "worktree_source",
        "proof",
        "first_command",
        "first_command_hold",
    ] {
        for value in [None, Some(Bson::from("other"))] {
            let row = with(&row, field, value);
            let (answer, reads) = answered(&claim, (&current, &row), stored.clone()).await;
            assert_eq!(answer.unwrap(), Answer::Superseded, "{field}");
            assert!(reads.is_empty());
        }
    }
    let changes: [fn(&mut Agent); 6] = [
        |agent| agent.created_at.push('0'),
        |agent| agent.creation_fingerprint.push('0'),
        |agent| agent.status = AgentStatus::Stopping,
        |agent| agent.conversation.conversation_id = Some("other".into()),
        |agent| agent.conversation.conversation_id = None,
        |agent| agent.conversation.runtime_generation = Some(2),
    ];
    for (at, change) in changes.into_iter().enumerate() {
        let mut current = current.clone();
        change(&mut current);
        let (answer, _) = answered(&claim, (&current, &row), stored.clone()).await;
        assert_eq!(answer.unwrap(), Answer::Superseded, "change {at}");
    }
}

#[tokio::test]
async fn a_changed_receipt_leaves_a_start_unresolved() {
    let claim = claim();
    let (current, row, stored) = published(&claim);
    for field in [
        "open_provenance",
        "resolved_skills",
        "worktree",
        "claim_log_head",
        "source_log_head",
        "logs",
        "sandbox_event",
    ] {
        let row = with(&row, field, Some(Bson::from("other")));
        let (answer, _) = answered(&claim, (&current, &row), stored.clone()).await;
        assert_eq!(answer.unwrap(), Answer::Unresolved, "{field}");
    }
    for leftover in [
        "startup_open_payload",
        "startup_open_provenance",
        "startup_open_resolved_skills",
    ] {
        for value in [Bson::from("left"), Bson::Null] {
            let mut row = row.clone();
            row.insert(leftover, value);
            let (answer, reads) = answered(&claim, (&current, &row), stored.clone()).await;
            assert_eq!(answer.unwrap(), Answer::Unresolved, "{leftover}");
            assert_eq!(reads.len(), 3);
        }
    }
    // An older receipt has neither skills nor positions.
    let mut older = with(&row, "resolved_skills", None);
    older = with(&older, "claim_log_head", None);
    older = with(&older, "source_log_head", None);
    let (answer, _) = answered(&claim, (&current, &older), stored).await;
    assert_eq!(answer.unwrap(), Answer::Replayed);
}

#[tokio::test]
async fn a_first_command_is_released_by_its_start() {
    let mut claim = claim();
    let receipt = command().receipt;
    claim.first_command = Some(receipt.clone());
    claim.first_command_hold = Some("hold".into());
    let (mut current, mut row, stored) = published(&claim);
    row.insert(EVIDENCE, record_bson(&receipt).unwrap());
    row.insert("hold_fixture", "hold");
    let (answer, _) = answered(&claim, (&current, &row), stored.clone()).await;
    assert_eq!(answer.unwrap(), Answer::Unresolved);
    current.title = Some(RELEASED.into());
    let mut same = row.clone();
    same.extend(agent_document(&current).unwrap());
    let (answer, _) = answered(&claim, (&current, &same), stored.clone()).await;
    assert_eq!(answer.unwrap(), Answer::Replayed);
    for (field, value) in [("hold_fixture", "other"), (EVIDENCE, "damaged")] {
        let mut row = same.clone();
        row.insert(field, value);
        let (answer, _) = answered(&claim, (&current, &row), stored.clone()).await;
        assert_eq!(answer.unwrap(), Answer::Unresolved, "{field}");
    }
}

#[tokio::test]
async fn damaged_evidence_leaves_a_start_unresolved() {
    let claim = claim();
    let (current, mut row, stored) = published(&claim);
    row.insert(EVIDENCE, "damaged");
    let (answer, reads) = answered(&claim, (&current, &row), stored.clone()).await;
    assert_eq!(answer.unwrap(), Answer::Unresolved);
    assert_eq!(reads.len(), 3);
    row.insert(EVIDENCE, "driver");
    let (answer, _) = answered(&claim, (&current, &row), stored).await;
    assert!(matches!(answer, Err(GuardedWriteError::Mongo(_))));
}

#[test]
fn a_damaged_log_is_reported() {
    let damaged = SandboxStoreError::Corrupt("entry".into());
    let text = damaged.to_string();
    let refused = log_failure(TransactionLogError::Domain(damaged));
    assert!(matches!(refused, GuardedWriteError::Invalid(reason) if reason == text));
    let failed = TransactionLogError::Driver(super::store_errors::driver_error("no log"));
    let failed = log_failure(failed);
    assert!(
        matches!(failed, GuardedWriteError::Mongo(error) if error.to_string().contains("no log"))
    );
}

#[tokio::test]
async fn a_log_position_has_one_stored_form() {
    let claim = claim();
    let (current, row, stored) = published(&claim);
    for (field, value) in [
        ("claim_log_head", Bson::Int32(1)),
        ("claim_log_head", Bson::Double(1.0)),
        ("source_log_head", Bson::Null),
        ("source_log_head", Bson::Int64(2)),
    ] {
        let row = with(&row, field, Some(value));
        let (answer, _) = answered(&claim, (&current, &row), stored.clone()).await;
        assert_eq!(answer.unwrap(), Answer::Unresolved, "{field}");
    }
    // No other type is a position, and no other number is this one.
    for (kind, value) in super::bson_values::every_value() {
        for field in ["claim_log_head", "source_log_head"] {
            let row = with(&row, field, Some(value.clone()));
            let (answer, _) = answered(&claim, (&current, &row), stored.clone()).await;
            assert_eq!(answer.unwrap(), Answer::Unresolved, "{field} {kind}");
        }
    }
}

#[tokio::test]
async fn a_claim_below_a_later_fence_is_stale() {
    let claim = claim();
    let (_, mut row, _) = published(&claim);
    for (fence, refused) in [(1_i64, None), (2, Some(Answer::StaleFence))] {
        row.insert("op_lease", doc! {"op_fence": fence});
        let peer = serve(vec![("agents", row.clone())]).await;
        let mut session = peer.client.start_session().await.unwrap();
        let answer = peer.store().startup_fenced_out(&claim, &mut session).await;
        assert_eq!(answer.unwrap(), refused);
    }
    let peer = serve(Vec::new()).await;
    let mut session = peer.client.start_session().await.unwrap();
    let answer = peer.store().startup_fenced_out(&claim, &mut session).await;
    assert_eq!(answer.unwrap(), Some(Answer::Superseded));
}

#[test]
fn a_receipt_names_its_claim() {
    let claim = ReadyClaim {
        operation: "operation",
        fence: 4,
        member: "member",
        created_at: "created",
        request: "request",
    };
    let own = ReadyReceipt {
        operation: Some("operation"),
        fence: Some(4),
        member: Some("member"),
        created_at: Some("created"),
        request: Some("request"),
    };
    assert!(receipt_named(&own, &claim));
    for text in [None, Some("other")] {
        for other in [
            ReadyReceipt {
                operation: text,
                ..own
            },
            ReadyReceipt {
                member: text,
                ..own
            },
            ReadyReceipt {
                created_at: text,
                ..own
            },
            ReadyReceipt {
                request: text,
                ..own
            },
        ] {
            assert!(!receipt_named(&other, &claim), "{other:?}");
        }
    }
    for fence in [None, Some(5), Some(-4)] {
        assert!(!receipt_named(&ReadyReceipt { fence, ..own }, &claim));
    }
    let largest = ReadyClaim {
        fence: u64::MAX,
        ..claim
    };
    assert!(receipt_named(
        &ReadyReceipt { fence: None, ..own },
        &largest
    ));
    let negative = ReadyReceipt {
        fence: Some(-1),
        ..own
    };
    assert!(!receipt_named(&negative, &largest));
}

#[test]
fn a_receipt_repeats_the_whole_claim() {
    for bits in 0..32_u8 {
        let [worktree, receiver, proof, first_command, first_command_hold] =
            [1, 2, 4, 8, 16].map(|bit| bits & bit != 0);
        let repeated = claim_repeated(RepeatedClaim {
            worktree,
            receiver,
            proof,
            first_command,
            first_command_hold,
        });
        assert_eq!(repeated, bits == 31);
    }
}

#[test]
fn only_a_serving_agent_is_replayed() {
    for (status, serves) in [
        (AgentStatus::Starting, false),
        (AgentStatus::Ready, true),
        (AgentStatus::Working, true),
        (AgentStatus::WaitingApproval, true),
        (AgentStatus::Paused, false),
        (AgentStatus::Stopping, false),
        (AgentStatus::Stopped, false),
        (AgentStatus::Restarting, false),
        (AgentStatus::Deleting, false),
        (AgentStatus::Failed, false),
        (AgentStatus::Deleted, false),
    ] {
        assert_eq!(still_serving(status, true), serves, "{status:?}");
        assert!(!still_serving(status, false));
    }
}

#[test]
fn a_publication_removes_its_request() {
    for bits in 0..32_u8 {
        let [recorded, attached, provenance, payload, skills] =
            [1, 2, 4, 8, 16].map(|bit| bits & bit != 0);
        let left = OpenRequest {
            provenance,
            payload,
            skills,
        };
        assert_eq!(
            open_settled(recorded, attached, left),
            bits == 3,
            "{left:?}"
        );
    }
}

#[test]
fn an_older_receipt_names_no_skills() {
    assert!(skills_kept(None));
    assert!(skills_kept(Some(true)));
    assert!(!skills_kept(Some(false)));
}

#[test]
fn a_worktree_is_kept_as_it_was_proved() {
    for bits in 0..8_u8 {
        let [parents, proved, stored] = [1, 2, 4].map(|bit| bits & bit != 0);
        for status in [
            WorktreeStatus::Creating,
            WorktreeStatus::Ready,
            WorktreeStatus::Removed,
        ] {
            let ready = status == WorktreeStatus::Ready;
            let kept = worktree_kept(parents, status, proved, stored);
            assert_eq!(kept, ready && bits == 7, "{status:?} {bits}");
        }
    }
}

#[test]
fn a_first_command_keeps_its_hold() {
    for (command, hold) in [(true, true), (true, false), (false, true), (false, false)] {
        assert_eq!(command_kept(command, hold), command && hold);
    }
}

#[test]
fn an_event_names_its_sandbox() {
    assert!(event_named("sandbox", "sandbox", true));
    assert!(!event_named("other", "sandbox", true));
    assert!(!event_named("sandbox", "sandbox", false));
}

#[test]
fn a_position_is_never_before_the_claim() {
    use StoredHead::{Absent, Number, Other};
    assert_eq!(source_head(3, Absent, Absent), Some(3));
    assert_eq!(source_head(3, Number(3), Number(3)), Some(3));
    assert_eq!(source_head(3, Number(3), Number(5)), Some(5));
    for (claimed, read) in [
        (Number(3), Number(2)),
        (Number(4), Number(5)),
        (Number(-3), Number(5)),
        (Number(3), Absent),
        (Absent, Number(3)),
        (Other, Other),
        (Absent, Other),
        (Number(3), Other),
    ] {
        assert_eq!(source_head(3, claimed, read), None, "{claimed:?} {read:?}");
    }
}

#[test]
fn a_log_reaches_both_entries() {
    assert!(entries_reached(true, 5, 5));
    assert!(entries_reached(true, 5, 9));
    assert!(!entries_reached(true, 5, 4));
    assert!(!entries_reached(false, 5, 5));
}

/// The entries belong to the Agent of the claim.
#[tokio::test]
async fn an_entry_of_another_agent_proves_nothing() {
    let claim = claim();
    let (current, row, stored) = published(&claim);
    let mut logs = ready(&claim).logs;
    logs[0].agent_id = AgentId("other".into());
    let row = with(&row, "logs", Some(record_bson(&logs).unwrap()));
    let (answer, _) = answered(&claim, (&current, &row), stored).await;
    assert_eq!(answer.unwrap(), Answer::Unresolved);
}

#[test]
fn a_publication_stands_with_its_skills() {
    let kept = publication_kept::<&str>;
    let left = |[provenance, payload, skills]: [bool; 3]| OpenRequest {
        provenance,
        payload,
        skills,
    };
    let none = left([false; 3]);
    assert_eq!(kept(true, true, none, Some(Ok(true))), Ok(true));
    assert_eq!(kept(true, true, none, None), Ok(true));
    assert_eq!(kept(true, true, none, Some(Ok(false))), Ok(false));
    assert_eq!(kept(true, true, none, Some(Err("unread"))), Err("unread"));
    for (provenance, attached, left) in [
        (false, true, none),
        (true, false, none),
        (true, true, left([true, false, false])),
        (true, true, left([false, true, false])),
        (true, true, left([false, false, true])),
    ] {
        for named in [Some(Ok(true)), Some(Err("unread")), None] {
            assert_eq!(kept(provenance, attached, left, named), Ok(false));
        }
    }
}
