//! MongoDB profiler evidence for startup and retained reconciliation tests.
use super::*;
use futures_util::TryStreamExt as _;
use mongodb::bson::{Bson, DateTime};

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

pub(in crate::startup::recovery) async fn authority_read_after(
    db: &Database,
    since: DateTime,
) -> bool {
    commands(db, doc! {"$gt":since}).await.iter().any(|entry| {
        let Ok(command) = entry.get_document("command") else {
            return false;
        };
        let Ok(filter) = command.get_document("filter") else {
            return false;
        };
        command.get_str("find").ok() == Some("sandboxes")
            && command
                .get_document("sort")
                .ok()
                .is_some_and(|sort| sort.get_i32("_id").ok() == Some(1))
            && filter
                .get_document("retained_sandbox_quarantine")
                .and_then(|predicate| predicate.get_bool("$exists"))
                .ok()
                == Some(false)
            && filter.keys().all(|key| {
                key == "retained_sandbox_quarantine"
                    || (key == "_id"
                        && filter
                            .get_document(key)
                            .is_ok_and(|id| id.contains_key("$gt")))
            })
            && number(entry.get("nreturned")) > 0
    })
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
