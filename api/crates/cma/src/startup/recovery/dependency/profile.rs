//! MongoDB profiler evidence for startup and retained reconciliation tests.
use super::*;
use futures_util::TryStreamExt as _;
use mongodb::bson::{Bson, DateTime};

mod authority_log;
pub(in crate::startup::recovery) use authority_log::{mark_inventory, AuthorityLog};

pub(in crate::startup::recovery) const APP: &str = "e1-startup";
const HISTORY: &[&str] = &[
    "sandboxes",
    "workspaces",
    "worktrees",
    "agents",
    "agent_commands",
    "outbox_debts",
    "runtime_backend_routes",
];

pub(in crate::startup::recovery) async fn clock(db: &Database) -> DateTime {
    *db.run_command(doc! {"hello":1})
        .await
        .unwrap()
        .get_datetime("localTime")
        .unwrap()
}

async fn commands(db: &Database, interval: Document) -> Vec<Document> {
    db.collection("system.profile")
        .find(doc! {"appName": APP, "ts": interval, "$or":[
            {"command.find": {"$in": HISTORY}},
            {"command.aggregate": {"$in": HISTORY}},
            {"command.count": {"$in": HISTORY}},
            {"command.getMore": {"$exists": true}, "$or": [
                {"command.collection": {"$in": HISTORY}},
                {"originatingCommand.find": {"$in": HISTORY}},
                {"originatingCommand.aggregate": {"$in": HISTORY}},
            ]},
        ]})
        .sort(doc! {"$natural":1})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap()
}

pub(in crate::startup::recovery) async fn assert_no_startup_ddl(
    db: &Database,
    launched: DateTime,
    first_response: DateTime,
) {
    let unexpected = db
        .collection::<Document>("system.profile")
        .find_one(doc! {
            "appName": APP, "ts": {"$gte": launched, "$lte": first_response},
            "$or": [
                {"command.create": {"$exists": true}},
                {"command.createIndexes": {"$exists": true}},
                {"command.collMod": {"$exists": true}},
                {"command.dropIndexes": {"$exists": true}},
                {"command.drop": {"$exists": true}},
                {"command.renameCollection": {"$exists": true}},
            ],
        })
        .await
        .unwrap();
    assert!(
        unexpected.is_none(),
        "runtime issued MongoDB DDL before readiness: {unexpected:?}"
    );
}

pub(in crate::startup::recovery) async fn assert_self_owned_sandbox_detail(
    db: &Database,
    http: &reqwest::Client,
    url: &str,
    subject: &str,
) {
    let request_start = clock(db).await;
    let response = http.get(url).send().await.unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let request_end = clock(db).await;
    let commands: Vec<Document> = db
        .collection::<Document>("system.profile")
        .find(doc! {
            "appName": APP,
            "ts": {"$gte": request_start, "$lte": request_end},
            "command.find": "sandbox_admissions",
            "command.filter._id": subject,
        })
        .projection(doc! {"_id": 0, "command.readConcern": 1})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    assert!(
        commands.iter().all(|entry| {
            entry
                .get_document("command")
                .and_then(|command| command.get_document("readConcern"))
                .and_then(|concern| concern.get_str("level"))
                .ok()
                == Some("linearizable")
        }),
        "Sandbox admission reads must be linearizable: {commands:?}"
    );
    let admission_reads = commands.len();
    assert_eq!(
        admission_reads, 2,
        "expected one opening and one final admission read"
    );
    println!("sandbox_detail_admission_reads={admission_reads}");
}

pub(in crate::startup::recovery) async fn assert_no_historical_scan(
    db: &Database,
    launched: DateTime,
    first_response: DateTime,
) {
    let receipt = db
        .collection::<Document>("system.profile")
        .find_one(doc! {
            "appName": APP, "ts": {"$gte": launched, "$lte": first_response},
            "command.find": cma_service_migrations::atomic_lifecycle::LEDGER,
            "command.filter._id": format!("completed:{}", cma_service_migrations::atomic_lifecycle::MIGRATION_ID),
            "nreturned": 1,
        })
        .await
        .unwrap();
    assert!(
        receipt.is_some(),
        "Mongo profiling must observe the candidate's readiness receipt read"
    );
    let evidence = commands(db, doc! {"$gte":launched, "$lte":first_response}).await;
    assert!(
        !has_historical_scan(&evidence),
        "Mongo command profile shows a historical scan before the readiness response"
    );
}

fn has_historical_scan(evidence: &[Document]) -> bool {
    let mut examined = 0;
    evidence.iter().any(|entry| {
        let full_scan = entry
            .get_str("planSummary")
            .is_ok_and(|plan| plan.contains("COLLSCAN"));
        examined += number(entry.get("docsExamined"))
            .max(number(entry.get("keysExamined")))
            .max(1);
        full_scan || examined >= 1_000
    })
}

fn number(value: Option<&Bson>) -> i64 {
    match value {
        Some(Bson::Int32(number)) => i64::from(*number),
        Some(Bson::Int64(number)) => *number,
        _ => 0,
    }
}

#[test]
fn authority_witness_requires_a_successful_scoped_reconciliation_page() {
    use authority_log::successful_page;
    use serde_json::json;

    let buckets = (0..layer2_core::SHARD_BUCKET_COUNT).collect::<Vec<_>>();
    let mut entry = json!({
        "command": {
            "find": "sandboxes", "sort": {"_id": 1}, "limit": 33,
            "filter": {
                "shard_id": {"$in": buckets},
                "retained_sandbox_quarantine": {"$exists": false}
            }
        },
        "nreturned": 33
    });
    assert!(successful_page(&entry));
    entry["command"]["filter"]["_id"] = json!({"$gt":"sbx_fixture_00031"});
    entry["nreturned"] = json!(3);
    assert!(successful_page(&entry));

    let mut empty = entry.clone();
    empty["nreturned"] = json!(0);
    assert!(!successful_page(&empty));
    let mut failed = entry.clone();
    failed["errCode"] = json!(50);
    assert!(!successful_page(&failed));
    let mut unrelated = entry.clone();
    unrelated["command"]["filter"]["owner"] = json!("fixture-owner");
    assert!(!successful_page(&unrelated));
    let mut point_lookup = entry.clone();
    point_lookup["command"]["filter"]["_id"] = json!({"$in":["sbx_fixture_00031"]});
    assert!(!successful_page(&point_lookup));
    let mut partial = entry.clone();
    partial["command"]["filter"]["shard_id"]["$in"] = json!([0, 1]);
    assert!(!successful_page(&partial));
    let mut narrowed = entry.clone();
    narrowed["command"]["filter"]["shard_id"]["$lt"] = json!(2);
    assert!(!successful_page(&narrowed));
    entry["command"]["filter"]
        .as_object_mut()
        .unwrap()
        .remove("shard_id");
    assert!(!successful_page(&entry));
}

#[test]
fn historical_scan_accumulates_documents_across_cursor_continuations() {
    let mut evidence = vec![
        doc! {"command":{"aggregate":"sandboxes"}, "cursorid":7_i64, "docsExamined":400},
        doc! {"command":{"getMore":7_i64, "collection":"sandboxes"}, "docsExamined":400},
        doc! {"command":{"getMore":11_i64, "collection":"sandboxes"}, "docsExamined":100},
    ];
    assert!(!has_historical_scan(&evidence));
    evidence.push(doc! {"command":{"getMore":7_i64, "collection":"sandboxes"}, "keysExamined":200});
    assert!(has_historical_scan(&evidence));
    assert!(has_historical_scan(&[doc! {
        "command":{"aggregate":"sandboxes","pipeline":[{"$count":"quarantined"}]},
        "keysExamined":50_000,
    }]));
}

#[test]
fn historical_scan_accumulates_completed_pages_and_route_lookups() {
    let mut evidence =
        vec![doc! {"command":{"find":"sandboxes", "limit":50}, "docsExamined":50}; 18];
    let route = doc! {"command":{"find":"runtime_backend_routes", "limit":1}, "keysExamined":1};
    assert!(HISTORY.contains(&"runtime_backend_routes"));
    assert!(!has_historical_scan(&evidence));
    evidence.extend(std::iter::repeat_n(route, 100));
    assert!(has_historical_scan(&evidence));
}
