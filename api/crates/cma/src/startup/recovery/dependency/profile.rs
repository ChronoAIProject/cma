//! MongoDB profiler evidence for startup and retained reconciliation tests.
use super::*;
use futures_util::TryStreamExt as _;
use layer2_core::SHARD_BUCKET_COUNT;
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

// Scoped recovery reads 32 candidates plus one row to detect a continuation.
const AUTHORITY_PAGE_LIMIT: i64 = 33;
const AUTHORITY_CONTROL_APP: &str = "e1-authority-profile-control";

fn authority_page_filter() -> Document {
    // The one serving member in this fixture owns every Sandbox bucket.
    let buckets = (0..SHARD_BUCKET_COUNT).map(i32::from).collect::<Vec<_>>();
    doc! {
        "shard_id": {"$in": buckets},
        "retained_sandbox_quarantine": {"$exists": false},
    }
}

pub(in crate::startup::recovery) async fn check_authority_profile_control(
    db: &Database,
    runtime_uri: &str,
) {
    let before_control = clock(db).await;
    let mut options = mongodb::options::ClientOptions::parse(runtime_uri)
        .await
        .unwrap();
    options.app_name = Some(AUTHORITY_CONTROL_APP.to_owned());
    let control = mongodb::Client::with_options(options)
        .unwrap()
        .database(db.name());
    let mut cursor = control
        .collection::<Document>("sandboxes")
        .find(authority_page_filter())
        .sort(doc! {"_id": 1})
        .limit(AUTHORITY_PAGE_LIMIT)
        .await
        .unwrap();
    assert!(cursor.advance().await.unwrap());
    assert!(
        authority_read(db, AUTHORITY_CONTROL_APP, doc! {"$gte": before_control}).await,
        "the profiler must record the scoped authority control"
    );
}

pub(in crate::startup::recovery) async fn inventory_release_boundary(db: &Database) -> DateTime {
    let released_at = clock(db).await;
    // Let the profiler clock advance before the provider can return inventory.
    while clock(db).await <= released_at {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    released_at
}

pub(in crate::startup::recovery) async fn assert_authority_held(
    db: &Database,
    launched: DateTime,
    released_at: DateTime,
) {
    assert!(
        !authority_read(db, APP, doc! {"$gte": launched, "$lte": released_at}).await,
        "reconciliation must wait for provider inventory"
    );
}

pub(in crate::startup::recovery) async fn authority_read_after(
    db: &Database,
    released_at: DateTime,
) -> bool {
    authority_read(db, APP, doc! {"$gt": released_at}).await
}

async fn authority_read(db: &Database, app_name: &str, interval: Document) -> bool {
    let filter = authority_page_filter();
    let rows: Vec<Document> = db
        .collection::<Document>("system.profile")
        .find(doc! {"appName": app_name, "ts": interval, "command.find": "sandboxes"})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    rows.iter().any(|entry| is_authority_page(entry, &filter))
}

fn is_authority_page(entry: &Document, expected: &Document) -> bool {
    let Ok(command) = entry.get_document("command") else {
        return false;
    };
    let Ok(filter) = command.get_document("filter") else {
        return false;
    };
    let cursor_fields = match filter.get("_id") {
        None => 0,
        Some(Bson::Document(cursor))
            if cursor.len() == 1 && cursor.get_str("$gt").is_ok_and(|id| !id.is_empty()) =>
        {
            1
        }
        _ => return false,
    };
    command.get_str("find").ok() == Some("sandboxes")
        && command.get_document("sort").ok() == Some(&doc! {"_id": 1})
        && number(command.get("limit")) == AUTHORITY_PAGE_LIMIT
        && filter.len() == expected.len() + cursor_fields
        && expected
            .iter()
            .all(|(key, value)| filter.get(key) == Some(value))
        && (1..=AUTHORITY_PAGE_LIMIT).contains(&number(entry.get("nreturned")))
        && !entry.contains_key("errCode")
        && !entry.contains_key("exception")
}

#[test]
fn authority_witness_requires_a_successful_scoped_reconciliation_page() {
    let expected = authority_page_filter();
    let mut command = doc! {
        "find": "sandboxes", "filter": &expected, "sort": {"_id": 1}, "limit": AUTHORITY_PAGE_LIMIT,
    };
    let profile = |command: &Document, returned: i32| {
        doc! {"command": command, "nreturned": returned}
    };
    assert!(is_authority_page(&profile(&command, 33), &expected));

    let filter = command.get_document_mut("filter").unwrap();
    filter.insert("_id", doc! {"$gt": "sbx_fixture_00031"});
    assert!(is_authority_page(&profile(&command, 3), &expected));
    assert!(!is_authority_page(&profile(&command, 0), &expected));

    let mut failed = profile(&command, 1);
    failed.insert("errCode", 50);
    assert!(!is_authority_page(&failed, &expected));

    let mut other = command.clone();
    other
        .get_document_mut("filter")
        .unwrap()
        .insert("owner", "fixture-owner");
    assert!(!is_authority_page(&profile(&other, 1), &expected));

    let mut partial = command.clone();
    partial
        .get_document_mut("filter")
        .unwrap()
        .insert("shard_id", doc! {"$in": [0, 1]});
    assert!(!is_authority_page(&profile(&partial, 1), &expected));

    let mut global = command;
    global
        .get_document_mut("filter")
        .unwrap()
        .remove("shard_id");
    assert!(!is_authority_page(&profile(&global, 1), &expected));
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
