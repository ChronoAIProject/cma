use super::*;
use crate::sandbox_metrics::{Filters, Metric, ReportQuery, ReportStatus, Scope, Summary};
use mongodb::Client;
use uuid::Uuid;

const REPORT_BYTES: i64 = 64 * 1024;
const PROJECTIONS: &str = "projection_fixture";

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn aggregate_projection_binds_actual_mongo_contributors_and_replays_publication() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("MongoDB test fixture");
    let client = Client::with_uri_str(uri).await.unwrap();
    let database = client.database(&format!("projection_fixture_{}", Uuid::new_v4().simple()));
    let store = ReportingStore::new(
        client,
        database.clone(),
        b"projection boundary fixture",
        tx::Policy {
            open: |_| Box::pin(async { Ok(()) }),
            commit: |session| Box::pin(async move { session.commit_transaction().await }),
            abort: |session| Box::pin(async move { session.abort_transaction().await }),
            backoff: |_| Box::pin(async {}),
        },
    );
    let result = tokio::spawn(check_projection(store)).await;
    database.drop().await.unwrap();
    result.unwrap();
}

async fn check_projection(store: ReportingStore) {
    let at = crate::now() / 60 * 60;
    let query = ReportQuery {
        from: at - 120,
        to: at - 60,
        step_seconds: 60,
        filters: Filters::default(),
    };
    let report = Report {
        schema_version: 1,
        report_id: "report_fixture".into(),
        status: ReportStatus::Pending,
        report_complete: false,
        scope: Scope { principal: "owner_fixture".into(), admin: false },
        effective_range: query.range(),
        query,
        as_of: at,
        measurement_cutoff: at - 60,
        expires_at: at + 600,
        allocation_watermark: String::new(),
        mapping_revision: 0,
        available_from: None,
        tracking_started_at: None,
        warnings: Vec::new(),
        source_health: "pending".into(),
        summary: Some(Summary { sandbox_count: 2, ..Summary::default() }),
        poll_url: String::new(),
        retry_after_seconds: 2,
    };
    let lease = ReportLease {
        report,
        holder: "worker_fixture".into(),
        generation: 4,
        slot: "report:0".into(),
        view: None,
    };
    let id = &lease.report.report_id;
    let until = (at + 600) as i64;
    let jobs = store.collection(JOBS);
    jobs.insert_one(doc! {
        "_id": id, "state": "running", "generation": lease.generation,
        "lease_holder": &lease.holder, "lease_until": until, "logical_expires_at": until,
        "row_count": 2_i64, "chart_count": 6_i64, "reserved_bytes": REPORT_BYTES,
        "bytes": 0_i64,
    })
    .await
    .unwrap();
    store.collection(ROWS).insert_many([
        doc! {"report_id": id, "owner": "owner_fixture", "sandbox_id": "sandbox_one"},
        doc! {"report_id": id, "owner": "owner_fixture", "sandbox_id": "sandbox_two"},
        doc! {"report_id": "different_report", "owner": "foreign_owner", "sandbox_id": "other_sandbox"},
    ])
    .await
    .unwrap();
    let mut charts = Vec::new();
    for sandbox in ["sandbox_one", "sandbox_two"] {
        for metric in [Metric::Cpu, Metric::Memory, Metric::Disk] {
            charts.extend(crate::chart_documents(
                &lease.report, sandbox, "owner_fixture", metric, Vec::new(), &[],
            ).unwrap());
        }
    }
    store.collection(CHARTS).clone_with_type::<RawDocumentBuf>()
        .insert_many(charts).await.unwrap();

    let (batch, rows, charts) = store.build_projections(&lease, &lease.report, REPORT_BYTES).await.unwrap();
    assert_eq!((rows, charts), (2, 6));
    let documents = batch.into_documents();
    let contributors = documents.iter().filter(|document| document.get_str("kind").ok() == Some("contributor"));
    assert_eq!(contributors.map(|row| row.get_str("contributor").unwrap()).collect::<Vec<_>>(), ["owner_fixture"]);
    let bytes = documents.iter().map(|row| row.as_bytes().len() as i64).sum();
    for _ in 0..2 {
        assert!(store.persist_projections(&lease, &documents, bytes, (rows, charts), REPORT_BYTES, PROJECTIONS).await.unwrap());
    }
    let projection = store.collection(PROJECTIONS);
    assert_eq!(projection.count_documents(doc! {"report_id": id}).await.unwrap(), documents.len() as u64);
    let job = jobs.find_one(doc! {"_id": id}).await.unwrap().unwrap();
    assert_eq!(job.get_i64(GENERATION_FIELD).unwrap(), lease.generation);
    let manifest = job.get_document(MANIFEST_FIELD).unwrap();
    assert_eq!(job.get_i64("bytes").unwrap(), manifest.get_i64("bytes").unwrap());
    assert!(job.get_i64("bytes").unwrap() > bytes);
}
