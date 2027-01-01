use super::{
    agent_log_legacy_proof::{agent_at, LentStore},
    played_server,
};
use cma_core_store::{
    agent_log_segments::{
        capture::{rules::*, *},
        preview_budget::PreviewBudget,
        transaction_scope::{TransactionIdentity, TransactionScope},
        TransactionLogError,
    },
    agent_log_storage::QUARANTINE_FIELD,
};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

/// A scope whose Agent row is prepared. Its identity is the one of a started transaction.
pub(super) struct Scope {
    session: ClientSession,
    row: Option<Document>,
    started: TransactionScope<'static>,
}

impl Scope {
    pub(super) async fn without_row(store: &LentStore) -> Self {
        Self::with_row(store, None).await
    }
    pub(super) async fn with_row(store: &LentStore, row: Option<Document>) -> Self {
        let session = store.session().await;
        let (client, _) = played_server::start().await;
        let begun = Box::leak(Box::new(client.start_session().await.unwrap()));
        let started = TransactionScope::start(begun).await.unwrap();
        Self {
            session,
            row,
            started,
        }
    }
}

impl CaptureScope for Scope {
    type Identity = TransactionIdentity;

    fn identity(&self) -> TransactionIdentity {
        self.started.identity()
    }
    fn require(&self, identity: &TransactionIdentity) -> Result<(), SandboxStoreError> {
        self.started.require(identity)
    }
    fn session(&mut self) -> &mut ClientSession {
        &mut self.session
    }
    fn find_agent<'a>(
        &'a mut self,
        _: &'a Collection<Document>,
        filter: Document,
    ) -> BoxFuture<'a, mongodb::error::Result<Option<Document>>> {
        assert_eq!(filter, doc! { "_id": "agt_fixture" });
        Box::pin(async { Ok(self.row.clone()) })
    }
}

fn refusal<T>(result: Result<T, TransactionLogError>) -> &'static str {
    match result {
        Ok(_) => "captured",
        Err(TransactionLogError::Driver(_)) => "driver",
        Err(TransactionLogError::Domain(error)) => match error {
            SandboxStoreError::Corrupt(_) => "corrupt",
            SandboxStoreError::Unavailable(_) => "unavailable",
            SandboxStoreError::SequenceConflict => "changed",
            SandboxStoreError::Conflict => "conflict",
            _ => "other",
        },
    }
}

#[tokio::test]
async fn a_capture_reads_its_source_within_its_own_bounds() {
    let store = LentStore::new(true).await;
    let mut scope = Scope::without_row(&store).await;
    let agent = agent_at(4);
    for (mode, expected) in [
        (CaptureMode::Transaction, "unavailable"),
        (CaptureMode::Snapshot, "driver"),
        (CaptureMode::PrivacyExport, "driver"),
    ] {
        let read = capture(store.logs(), &agent, scope.session(), mode).await;
        assert_eq!(refusal(read), expected);
    }
    let mut budget = PreviewBudget::new();
    let read = preview(store.logs(), &agent, scope.session(), &mut budget).await;
    assert_eq!(refusal(read), "driver");

    let stored = |last: i64| doc! { "last": last, "document_schema_version": 1_i64 };
    let mut quarantined = stored(4);
    quarantined.insert(QUARANTINE_FIELD, doc! { "format": 1_i64 });
    for (row, whole, segmented) in [
        (None, "corrupt", None),
        (Some(stored(3)), "changed", Some("changed")),
        (Some(quarantined), "corrupt", Some("conflict")),
        (Some(stored(4)), "driver", Some("conflict")),
    ] {
        scope.row = row.clone();
        let read = capture_transaction(store.logs(), &agent, &mut scope).await;
        assert_eq!(refusal(read), whole);
        if let (Some(row), Some(expected)) = (row, segmented) {
            let read =
                capture_transaction_segmented_row(store.logs(), &agent, &row, None, &mut scope);
            assert_eq!(refusal(read.await), expected);
        }
    }

    let source = |mode, segmented: bool| capture_source(mode, segmented.then_some(&2_i64));
    use CaptureMode::{PrivacyExport, Snapshot, Transaction};
    assert!(permits_session(Snapshot) && permits_session(PrivacyExport));
    assert_eq!(source(PrivacyExport, false), CaptureSource::Refused);
    assert_eq!(source(PrivacyExport, true), CaptureSource::Export);
    assert_eq!(source(Snapshot, false), CaptureSource::Legacy);
    assert_eq!(source(Transaction, true), CaptureSource::Segmented);

    let same = |mode, id: i32, time, database| {
        let (own, current) = (doc! { "id": 1 }, doc! { "id": id });
        let captured = SnapshotStamp {
            session: &own,
            time: Some((7, 1)),
            database: "cma",
        };
        let current = SnapshotStamp {
            session: &current,
            time,
            database,
        };
        snapshot_matches(mode, captured, current, <Document as PartialEq>::eq)
    };
    assert!(same(Snapshot, 1, Some((7, 1)), "cma"));
    assert!(!same(PrivacyExport, 1, Some((7, 1)), "cma"));
    assert!(!same(Snapshot, 2, Some((7, 1)), "cma"));
    assert!(!same(Snapshot, 1, Some((7, 2)), "cma"));
    assert!(!same(Snapshot, 1, None, "cma"));
    assert!(!same(Snapshot, 1, Some((7, 1)), "other"));
    assert!(database_matches("cma", "cma") && !database_matches("cma", "other"));

    let tail = |kind| {
        let storage = StorageLimits {
            entries: 90,
            bytes: 900,
            preview_bytes: 70,
        };
        tail_limit(kind, 5, storage)
    };
    assert_eq!(head_limit(CaptureLimit::Export), Some((1_024, 8_388_608)));
    assert_eq!(head_limit(CaptureLimit::Preview), None);
    assert_eq!(tail(CaptureLimit::Standard), (90, 900));
    assert_eq!(tail(CaptureLimit::Export), (5, 8_388_608));
    assert_eq!(tail(CaptureLimit::Preview), (5, 70));
    assert!(uses_certificate(CaptureLimit::Standard, true));
    assert!(!uses_certificate(CaptureLimit::Standard, false));
    assert!(!uses_certificate(CaptureLimit::Preview, true));
    assert!(reads_latest(1) && !reads_latest(0));
}
