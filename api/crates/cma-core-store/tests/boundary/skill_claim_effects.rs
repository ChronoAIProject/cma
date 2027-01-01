//! A pending skill is claimed by one member, with its parent and its receiver, or stays as it is.
use super::{
    history_log::HistoryLog,
    mongo_peer::{found, Peer},
    skill_result_fence,
    startup_parents::read_sandbox,
    store_errors::{driver_error, every_store_error},
};
use cma_core_store::{
    agent_inspection_park::settlement::AdmittedSession,
    agent_log_segments::TransactionLogError,
    agent_worker_store::skill_claim::{due::*, *},
    guarded::GuardedWriteError,
    sandbox_storage::agent_records::agent_document,
    transaction_terminal::guarded::GuardedSession,
    work_publication::rules::FenceFailure,
};
use futures_util::future::BoxFuture;
use layer2_core::{
    agent_ownership::{ScopedCandidate, WorkScope, PROTOCOL_VERSION},
    sandbox::{
        store::{SandboxStoreError, MAX_PAGE_SIZE},
        Agent,
    },
    sandbox_shard_id, AgentId, SandboxId,
};
use mongodb::{
    bson::{doc, Bson, DateTime, Document},
    error::Error,
};
use std::{
    collections::{BTreeSet, VecDeque},
    sync::Mutex,
    time::{Duration, SystemTime},
};

const SANDBOX: &str = "sbx_lifecycle";
/// 2026-09-05T00:30:01Z, after the fixture Agent became ready.
const NOW: u64 = 1_788_568_201;

fn now() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(NOW)
}

/// A ready Agent whose pending skill nobody holds.
fn due_agent() -> Agent {
    let mut agent = skill_result_fence::agent();
    agent.work.lease = None;
    agent.work.ready_at = "2026-09-05T00:30:00Z".into();
    agent
}

fn stored(agent: &Agent) -> Document {
    let mut row = agent_document(agent).unwrap();
    row.insert(
        "skill_claim_time",
        DateTime::from_millis(NOW as i64 * 1_000),
    );
    row
}

fn scope(buckets: &[u16]) -> WorkScope<'_> {
    WorkScope {
        member_instance_id: "member",
        protocol: PROTOCOL_VERSION,
        buckets,
        placement_revision: 3,
    }
}

fn candidate(agent: &Agent) -> ScopedCandidate<AgentId> {
    ScopedCandidate {
        id: agent.id.clone(),
        sandbox_id: agent.sandbox_id.clone(),
        shard_id: sandbox_shard_id(SANDBOX),
        placement_revision: 3,
    }
}

/// What the server does with the writes and the commits of a claim, in their order. Later ones succeed.
#[derive(Default)]
struct Script {
    row: Option<Document>,
    reads: Vec<Option<&'static str>>,
    writes: Vec<i32>,
    commits: Vec<Option<&'static str>>,
}

struct Ended {
    answer: Result<Option<Agent>, SandboxStoreError>,
    sent: Vec<Document>,
}

impl Ended {
    /// The name of each command with its collection.
    fn steps(&self) -> Vec<String> {
        let step = |command: &Document| {
            let (name, value) = command.iter().next().unwrap();
            value
                .as_str()
                .map_or(name.clone(), |on| format!("{name} {on}"))
        };
        self.sent.iter().map(step).collect()
    }

    /// The first update of this collection.
    fn update(&self, collection: &str) -> &Document {
        let named = |command: &&Document| command.get_str("update").ok() == Some(collection);
        let command = self.sent.iter().find(named).unwrap();
        command.get_array("updates").unwrap()[0]
            .as_document()
            .unwrap()
    }
}

fn open<'a>(
    store: &'a HistoryLog,
    member: Option<&'a str>,
) -> BoxFuture<'a, Result<AdmittedSession, SandboxStoreError>> {
    Box::pin(async move {
        assert_eq!(member, None, "no owner holds an unowned Agent");
        let client = cma_core_store::agent_log_segments::log_store::SegmentLogStore::client(store);
        let session = client.start_session().await.unwrap();
        Ok((GuardedSession::new(session, false), None))
    })
}

const STEPS: SkillClaimSteps<HistoryLog> = SkillClaimSteps {
    open,
    read_sandbox,
    create_owns_workspace: |_, _| panic!("no Workspace is claimed"),
    fence_owner: None,
    owner_fields: |_, id, fields| {
        assert_eq!(id.as_str(), "agt_fixture");
        fields.insert("owner_step", "called");
        Ok(())
    },
};

fn refused(label: &str) -> Option<Document> {
    Some(doc! {
        "ok": 0, "code": 13_i32, "codeName": "Fixture", "errmsg": "fixture failure",
        "errorLabels": [label],
    })
}

async fn claim(script: Script) -> Ended {
    let agent = due_agent();
    let row = script.row.unwrap_or_else(|| stored(&agent));
    let (reads, writes, commits) = (
        Mutex::new(VecDeque::from(script.reads)),
        Mutex::new(VecDeque::from(script.writes)),
        Mutex::new(VecDeque::from(script.commits)),
    );
    let peer = Peer::start(move |command| {
        if command.contains_key("aggregate") {
            return match reads.lock().unwrap().pop_front().flatten() {
                Some(label) => refused(label),
                None => found(command, vec![row.clone()]),
            };
        }
        if command.contains_key("update") {
            let matched = writes.lock().unwrap().pop_front().unwrap_or(1);
            return Some(doc! {"ok": 1, "n": matched, "nModified": matched});
        }
        if command.contains_key("commitTransaction") {
            return commits
                .lock()
                .unwrap()
                .pop_front()
                .flatten()
                .and_then(refused);
        }
        None
    })
    .await;
    let store = HistoryLog::new(&peer, Ok(vec![]));
    let buckets = [sandbox_shard_id(SANDBOX)];
    let asked = AskedSkill {
        scope: &scope(&buckets),
        candidate: &candidate(&agent),
        local: Some("member"),
        now: now(),
        lease_duration: Duration::from_secs(60),
    };
    let answer = claim_skill(&peer.store(), (&store, &STEPS), &asked).await;
    Ended {
        answer,
        sent: peer.sent(),
    }
}

const WHOLE: [&str; 4] = [
    "aggregate agents",
    "update sandboxes",
    "update agents",
    "commitTransaction",
];

#[tokio::test]
async fn a_claim_writes_its_parent_before_its_agent() {
    let ended = claim(Script::default()).await;
    assert_eq!(ended.steps(), WHOLE);
    let claimed = ended.answer.as_ref().unwrap().as_ref().unwrap();
    let before = due_agent();
    assert_eq!(claimed.revision, before.revision + 1);
    let lease = claimed.work.lease.as_ref().unwrap();
    assert_eq!(lease.holder, "member");
    assert_eq!(
        lease.expires_at,
        layer2_core::rfc3339_at(now() + Duration::from_secs(60))
    );

    let parent = ended.update("sandboxes");
    let selected = parent.get_document("q").unwrap();
    assert_eq!(*selected, claimed_parent(&before).unwrap());
    assert_eq!(selected.get_str("_id").unwrap(), SANDBOX);
    assert_eq!(selected.get_str("owner").unwrap(), "owner");
    assert_eq!(selected.get_str("status").unwrap(), "active");
    for absent in ["retirement_seal", "native_retirement_action_v1"] {
        assert_eq!(
            *selected.get_document(absent).unwrap(),
            doc! {"$exists": false}
        );
    }
    let capture = selected.get("record.lifecycle.checkpoint_capture");
    assert_eq!(capture, Some(&Bson::Null));
    let counted = doc! {"$inc": {"runtime_writer_claim_fence": 1_i64}};
    assert_eq!(*parent.get_document("u").unwrap(), counted);

    // The due query is repeated in the write, with the end of the new claim after the server time.
    let written = ended.update("agents");
    let selected = written.get_document("q").unwrap();
    assert_eq!(selected.get_str("_id").unwrap(), "agt_fixture");
    let selected = Bson::Document(selected.clone()).to_string();
    for part in ["$record.work.live_skills", "$work_ready_at", "$gt"] {
        assert!(selected.contains(part), "{part}");
    }
    let fields = written
        .get_document("u")
        .unwrap()
        .get_document("$set")
        .unwrap();
    assert_eq!(fields.get_str("owner_step").unwrap(), "called");
}

#[tokio::test]
async fn a_lost_step_leaves_the_skill_unclaimed() {
    let ended = claim(Script {
        writes: vec![0],
        ..Script::default()
    })
    .await;
    assert_eq!(ended.answer, Ok(None));
    let parent_lost = ["aggregate agents", "update sandboxes", "abortTransaction"];
    assert_eq!(ended.steps(), parent_lost);
    let ended = claim(Script {
        writes: vec![1, 0],
        ..Script::default()
    })
    .await;
    assert_eq!(ended.answer, Ok(None));
    assert_eq!(ended.steps(), [&WHOLE[..3], &["abortTransaction"]].concat());

    // A row that changed since the page was read is not claimed.
    let mut changed = due_agent();
    changed.work.ready_at = "2026-09-05T00:30:02Z".into();
    let ended = claim(Script {
        row: Some(stored(&changed)),
        ..Script::default()
    })
    .await;
    assert_eq!(ended.answer, Ok(None));
    assert_eq!(ended.steps(), ["aggregate agents", "abortTransaction"]);
}

#[tokio::test]
async fn a_damaged_row_is_reported() {
    let mut row = stored(&due_agent());
    row.remove("skill_claim_time");
    let ended = claim(Script {
        row: Some(row),
        ..Script::default()
    })
    .await;
    assert!(matches!(ended.answer, Err(SandboxStoreError::Corrupt(ref text)) if !text.is_empty()));
    assert_eq!(ended.steps(), ["aggregate agents", "abortTransaction"]);
}

#[tokio::test]
async fn only_a_passing_error_runs_the_claim_again() {
    const PASSING: Option<&str> = Some("TransientTransactionError");
    let aborted = ["aggregate agents", "abortTransaction"];
    let unavailable = |ended: &Ended| match &ended.answer {
        Err(SandboxStoreError::Unavailable(text)) => text.contains("fixture failure"),
        _ => false,
    };
    let ended = claim(Script {
        reads: vec![PASSING],
        commits: vec![PASSING],
        ..Script::default()
    })
    .await;
    assert!(ended.answer.as_ref().unwrap().is_some());
    assert_eq!(ended.steps(), [&aborted[..], &WHOLE, &WHOLE].concat());

    let ended = claim(Script {
        reads: vec![PASSING; 5],
        ..Script::default()
    })
    .await;
    assert_eq!(ended.answer, Err(SandboxStoreError::Conflict));
    assert_eq!(ended.steps(), aborted.repeat(5));

    let ended = claim(Script {
        reads: vec![Some("Other")],
        ..Script::default()
    })
    .await;
    assert!(unavailable(&ended));
    assert_eq!(ended.steps(), aborted);
    let ended = claim(Script {
        commits: vec![Some("Other")],
        ..Script::default()
    })
    .await;
    assert!(unavailable(&ended));
    assert_eq!(ended.steps(), WHOLE);
}

#[test]
fn each_step_error_keeps_its_category() {
    type Failure = FenceFailure<SandboxStoreError, Error>;
    for (name, error) in every_store_error() {
        let log = Failure::from(TransactionLogError::Domain(error.clone()));
        assert!(
            matches!(log, Failure::Domain(ref kept) if *kept == error),
            "{name}"
        );
    }
    let text = driver_error("fixture").to_string();
    for failure in [
        Failure::from(TransactionLogError::Driver(driver_error("fixture"))),
        Failure::from(GuardedWriteError::Mongo(driver_error("fixture"))),
    ] {
        assert!(matches!(failure, Failure::Driver(ref error) if error.to_string() == text));
    }
    let damaged = Failure::from(GuardedWriteError::Invalid("detail".into()));
    let corrupt = SandboxStoreError::Corrupt("detail".into());
    assert!(matches!(damaged, Failure::Domain(ref error) if *error == corrupt));
}

#[tokio::test]
async fn a_page_holds_only_due_rows_of_the_scope() {
    let shard = sandbox_shard_id(SANDBOX);
    let row = |id: &str| {
        doc! {"_id": id, "sandbox_id": SANDBOX, "shard_id": i32::from(shard)}
    };
    let with = |id: &str, field: &str, value: Bson| {
        let mut changed = row(id);
        changed.insert(field, value);
        changed
    };
    let mut nameless = row("nameless");
    nameless.remove("sandbox_id");
    let rows = vec![
        nameless,
        with("moved", "shard_id", Bson::Int32(i32::from(shard) + 1)),
        with(
            "damaged",
            "op_lease",
            doc! {"op_fence": 1_i64, "op_id": 7}.into(),
        ),
        with("settled", "op_lease", doc! {"op_fence": 1_i64}.into()),
        with("wide", "shard_id", Bson::Int64(i64::from(shard))),
        row("plain"),
        row("beyond"),
    ];
    let peer = Peer::start(move |command| found(command, rows.clone())).await;
    let core = peer.store();
    let holds = BTreeSet::from([AgentId("held".into())]);
    let buckets = [shard];
    let served = scope(&buckets);
    let page = |scope, local, limit| due_skills(&core, scope, local, now(), limit, &holds);

    let candidates = page(&served, Some("member"), 3).await.unwrap();
    let ids: Vec<_> = candidates.iter().map(|found| found.id.as_str()).collect();
    assert_eq!(ids, ["settled", "wide", "plain"]);
    for found in &candidates {
        assert_eq!(found.sandbox_id, SandboxId(SANDBOX.into()));
        assert_eq!((found.shard_id, found.placement_revision), (shard, 3));
    }
    let sent = peer.sent();
    let mut filter = due_filter(&served, &layer2_core::rfc3339_at(now()));
    filter.insert("_id", doc! {"$nin": ["held"]});
    assert_eq!(*sent[0].get_document("filter").unwrap(), filter);
    let order = doc! {"work_ready_at": 1, "_id": 1};
    assert_eq!(*sent[0].get_document("sort").unwrap(), order);
    let fields = doc! {"_id": 1, "sandbox_id": 1, "shard_id": 1, "op_lease": 1};
    assert_eq!(*sent[0].get_document("projection").unwrap(), fields);

    // A wrong size is refused for everybody, and nothing is read for another member.
    for limit in [0, MAX_PAGE_SIZE + 1] {
        let refused = page(&served, Some("other"), limit).await;
        assert!(matches!(refused, Err(SandboxStoreError::InvalidPage)));
    }
    let none = scope(&[]);
    let blank = WorkScope {
        member_instance_id: " ",
        ..scope(&buckets)
    };
    for (scope, local) in [
        (&served, Some("other")),
        (&none, Some("member")),
        (&blank, None),
    ] {
        assert!(page(scope, local, 3).await.unwrap().is_empty());
    }
    let named = |command: &Document| command.contains_key("find");
    assert!(!peer.sent().iter().any(named));
}

#[test]
fn the_due_query_keeps_its_text() {
    let filter = due_filter(&scope(&[4, 9]), "2026-09-05T00:30:01Z");
    let date = |field: &str| serde_json::json!({"$convert": {"input": field, "to": "date", "onError": null, "onNull": null}});
    let kind = |field: &str| serde_json::json!({"$type": field});
    let (ready, expiry) = (date("$work_ready_at"), date("$work_lease_expires_at"));
    let (fence, settled) = ("$op_lease.op_fence", "$agent_settled_operation");
    let settled_id = "$agent_settled_operation.operation_id";
    let settled_fence = "$agent_settled_operation.op_fence";
    let (origin_id, origin_fence) = (
        "$$skill.origin.operation_id",
        "$$skill.origin.originating_fence",
    );
    let skills = "$record.work.live_skills";
    let free_lease = serde_json::json!({"$and": [
        {"$in": [kind(fence), ["int", "long"]]},
        {"$gt": [fence, 0]},
        {"$or": [
            {"$eq": [{"$size": {"$objectToArray": "$op_lease"}}, 1]},
            {"$and": [
                {"$eq": [kind("$op_lease.op_id"), "string"]},
                {"$ne": ["$op_lease.op_id", ""]},
                {"$eq": [kind(settled), "object"]},
                {"$eq": [settled_id, "$op_lease.op_id"]},
                {"$in": [kind(settled_fence), ["int", "long"]]},
                {"$eq": [settled_fence, fence]},
            ]},
        ]},
    ]});
    let pending = serde_json::json!({"$let": {
        "vars": {"skill": {"$cond": [
            {"$isArray": skills}, {"$arrayElemAt": [skills, -1]}, null,
        ]}},
        "in": {"$and": [
            {"$eq": ["$$skill.status", "pending"]},
            {"$eq": [kind(origin_id), "string"]},
            {"$ne": [origin_id, ""]},
            {"$in": [kind(origin_fence), ["int", "long"]]},
            {"$gt": [origin_fence, 0]},
        ]},
    }});
    let expected = serde_json::json!({
        "shard_id": {"$in": [4, 9]},
        "status": "ready",
        "record.requested_stop_reason": null,
        "work_ready_at": {"$lte": "2026-09-05T00:30:01Z"},
        "owned_workspace_cleanup_admission_v1": {"$exists": false},
        "channel_reuse_cleanup_execution": {"$exists": false},
        "$expr": {"$and": [
            {"$eq": [kind("$status"), "string"]},
            {"$or": [
                {"$in": [kind("$op_lease"), ["missing", "null"]]},
                {"$cond": [{"$eq": [kind("$op_lease"), "object"]}, free_lease, false]},
            ]},
            {"$ne": [ready, null]},
            {"$lte": [ready, "$$NOW"]},
            {"$or": [
                {"$in": [kind("$work_lease_expires_at"), ["missing", "null"]]},
                {"$and": [{"$ne": [expiry, null]}, {"$lte": [expiry, "$$NOW"]}]},
            ]},
            pending,
        ]},
    });
    assert_eq!(serde_json::to_value(filter).unwrap(), expected);
}
