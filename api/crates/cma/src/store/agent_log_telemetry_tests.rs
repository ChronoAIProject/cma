use super::*;

#[derive(Clone, Default)]
struct Output(Arc<std::sync::Mutex<Vec<u8>>>);
impl std::io::Write for Output {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Output {
    type Writer = Self;
    fn make_writer(&'a self) -> Self {
        self.clone()
    }
}

#[tokio::test(start_paused = true)]
async fn final_emission_includes_scans_completed_or_cancelled_during_worker_drain() {
    use tracing::instrument::WithSubscriber;
    for completes in [false, true] {
        isolated_test(async {
            let output = Output::default();
            let subscriber = tracing_subscriber::fmt()
                .without_time()
                .with_ansi(false)
                .with_writer(output.clone())
                .finish();
            let mut shutdown = crate::shutdown::ShutdownCoordinator::new();
            let timer = crate::read_telemetry::spawn(shutdown.subscribe());
            let signal = shutdown.subscribe();
            let shared = counters();
            let (started, ready) = tokio::sync::oneshot::channel();
            shutdown.push(
                "fixture",
                tokio::spawn(TEST_COUNTERS.scope(shared, async move {
                    let mut scan = super::Scan::new(super::counters(), ScanCaller::Checkpoint);
                    scan.document(137);
                    started.send(()).unwrap();
                    crate::shutdown::signalled(signal).await;
                    timer.await.unwrap();
                    if completes {
                        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                        scan.complete();
                    } else {
                        std::future::pending::<()>().await;
                    }
                })),
            );
            ready.await.unwrap();
            let aborted = shutdown.drain().with_subscriber(subscriber).await;
            assert_eq!(aborted, usize::from(!completes));
            assert_eq!(
                &snapshot(ScanCaller::Checkpoint, completes)[..3],
                &[1, 1, 137]
            );
            let logs = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
            let scan_rows: Vec<_> = logs
                .lines()
                .filter(|line| line.contains("cma_agent_log_scan"))
                .collect();
            assert_eq!(scan_rows.len(), 4, "{logs}");
            assert!(scan_rows
                .iter()
                .all(|row| row.contains("caller=\"checkpoint\"")));
        })
        .await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn real_complete_scan_counts_success_corruption_and_failed_reads() {
    use super::super::{agent_log::log_document, agent_log_integrity::scan_collection};
    use layer2_core::{
        ids::AgentId,
        sandbox::{AgentLogEntry, AgentLogKind},
    };
    use mongodb::{
        bson::{doc, Document},
        Client,
    };
    let client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let database = client.database(&format!("cma_scan_{}", uuid::Uuid::new_v4().simple()));
    let collection = database.collection::<Document>("agent_log");
    let id = AgentId("agt_scan_fixture".into());
    let document = log_document(&AgentLogEntry {
        agent_id: id.clone(),
        seq: 1,
        appended_at: "2026-11-08T00:00:00Z".into(),
        kind: AgentLogKind::Deleted,
    })
    .unwrap();
    let bytes = document.to_vec().unwrap().len() as u64;
    collection.insert_one(document).await.unwrap();
    super::super::mongo_read_telemetry::isolated_test(isolated_test(async {
        let mut session = client.start_session().await.unwrap();
        for caller in CALLERS {
            assert!(scan_collection(
                caller,
                &collection,
                &id,
                1,
                &mut session,
                crate::store::agent_log_integrity::ScanOptions::new(false, Default::default()),
                |_| Ok(())
            )
            .await
            .is_ok());
            assert_eq!(&snapshot(caller, true)[..3], &[1, 1, bytes]);
            // Missing tail retains consumption without successful validation.
            assert!(scan_collection(
                caller,
                &collection,
                &id,
                2,
                &mut session,
                crate::store::agent_log_integrity::ScanOptions::new(false, Default::default()),
                |_| Ok(())
            )
            .await
            .is_err());
            assert_eq!(&snapshot(caller, false)[..3], &[1, 1, bytes]);
        }
        assert_eq!(
            super::super::mongo_read_telemetry::snapshot("agent_log"),
            [
                2 * CALLERS.len() as u64,
                CALLERS.len() as u64,
                2 * CALLERS.len() as u64,
                2 * CALLERS.len() as u64 * bytes
            ]
        );
        let caller = ScanCaller::Other;
        collection
            .update_one(doc! {}, doc! {"$set": {"seq": 7_i64}})
            .await
            .unwrap();
        assert!(scan_collection(
            caller,
            &collection,
            &id,
            1,
            &mut session,
            crate::store::agent_log_integrity::ScanOptions::new(false, Default::default()),
            |_| Ok(())
        )
        .await
        .is_err());
        assert_eq!(&snapshot(caller, false)[..3], &[2, 2, 2 * bytes]);
        let invalid = database.collection::<Document>("invalid\0collection");
        assert!(scan_collection(
            caller,
            &invalid,
            &id,
            1,
            &mut session,
            crate::store::agent_log_integrity::ScanOptions::new(false, Default::default()),
            |_| Ok(())
        )
        .await
        .is_err());
        assert_eq!(&snapshot(caller, false)[..3], &[3, 2, 2 * bytes]);
        assert_eq!(
            super::super::mongo_read_telemetry::snapshot("other"),
            [1, 1, 0, 0]
        );
        // Physical head refusal happens before querying and counts zero consumed bytes.
        assert!(scan_collection(
            caller,
            &collection,
            &id,
            10_129,
            &mut session,
            crate::store::agent_log_integrity::ScanOptions::new(false, Default::default()),
            |_| Ok(())
        )
        .await
        .is_err());
        assert_eq!(&snapshot(caller, false)[..3], &[4, 2, 2 * bytes]);
    }))
    .await;
    database.drop().await.unwrap();
}

#[path = "agent_log_telemetry_tests/cooperation.rs"]
mod cooperation;
