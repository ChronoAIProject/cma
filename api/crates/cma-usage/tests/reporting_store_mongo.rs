#![cfg(feature = "reporting")]

use cma_usage::{
    measured_receipt_at, metric_bindings,
    sandbox_metrics::{
        measured_evidence::batch::{EvidenceScope, FrozenEvidence},
        ReceiptQuery,
    },
    transaction_scope::Policy,
    MeasuredReceiptHistory, Progress, ReportingStore, CONTROL,
};
use futures_util::future::BoxFuture;
use mongodb::{
    bson::{doc, Document},
    Client, ClientSession, Collection,
};

const OWNER: &str = "owner-fixture";
const SANDBOX: &str = "sbx-fixture";

async fn store(name: &str) -> ReportingStore {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB required");
    let client = Client::with_uri_str(&uri).await.unwrap();
    let db = client.database(&format!("{name}_{}", uuid::Uuid::new_v4().simple()));
    let policy = Policy {
        open: |session| Box::pin(async move { session.start_transaction().await }),
        commit: |session| Box::pin(async move { session.commit_transaction().await }),
        abort: |session| Box::pin(async move { session.abort_transaction().await }),
        backoff: |_| Box::pin(async {}),
    };
    ReportingStore::new(client, db, &[19; 32], policy)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn progress_is_fenced_by_its_holder_and_reads_back() {
    let store = store("usage_progress").await;
    let controls = store.collection(CONTROL);
    controls
        .insert_one(doc! {"_id":"rollups","lease_until":0_i64})
        .await
        .unwrap();
    let empty = store.progress("rollups").await.unwrap();
    assert_eq!((empty.after, empty.from, empty.to), (None, 0, 0));

    assert!(store.lease("rollups", "holder", 70).await.unwrap());
    let saved = Progress {
        after: Some("sandbox-7".into()),
        from: 100,
        to: 200,
    };
    store
        .save_progress("rollups", "holder", &saved)
        .await
        .unwrap();
    assert!(store
        .save_progress("rollups", "other", &Progress::default())
        .await
        .is_err());
    let read = store.progress("rollups").await.unwrap();
    assert_eq!(read.after.as_deref(), Some("sandbox-7"));
    assert_eq!((read.from, read.to), (100, 200));

    controls
        .update_one(
            doc! {"_id":"rollups"},
            doc! {"$set":{"record":{"from":"wrong"}}},
        )
        .await
        .unwrap();
    assert!(store.progress("rollups").await.is_err());
    store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn first_binding_time_is_the_earliest_and_absent_without_rows() {
    let store = store("usage_bindings").await;
    assert_eq!(store.first_binding_at().await.unwrap(), None);
    let bindings = store.collection(metric_bindings::COLLECTION);
    bindings
        .insert_many([doc! {"valid_from":900_i64}, doc! {"valid_from":300_i64}])
        .await
        .unwrap();
    assert_eq!(store.first_binding_at().await.unwrap(), Some(300));
    bindings
        .insert_one(doc! {"valid_from":-5_i64})
        .await
        .unwrap();
    assert_eq!(store.first_binding_at().await.unwrap(), Some(u64::MAX - 4));
    bindings.insert_one(doc! {"other":1_i64}).await.unwrap();
    assert!(store.first_binding_at().await.is_err());
    store.db.drop().await.unwrap();
}

struct Ledger(Collection<Document>);

#[derive(Debug, PartialEq, Eq)]
enum LedgerError {
    Unavailable,
    Corrupt,
}

impl MeasuredReceiptHistory for Ledger {
    type Error = LedgerError;

    fn unavailable() -> Self::Error {
        LedgerError::Unavailable
    }
    fn corrupt() -> Self::Error {
        LedgerError::Corrupt
    }
    fn decode(&self, row: &Document) -> Result<FrozenEvidence, Self::Error> {
        let text = row.get_str("evidence").map_err(|_| LedgerError::Corrupt)?;
        FrozenEvidence::decode(text.as_bytes()).map_err(|_| LedgerError::Corrupt)
    }
    fn history<'a>(
        &'a self,
        _: &'a str,
        scope: &'a EvidenceScope,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<Vec<FrozenEvidence>, Self::Error>> {
        Box::pin(async move {
            let row = self
                .0
                .find_one(doc! {"sandbox_id":&scope.sandbox_id,"revision":1_i64})
                .session(session)
                .await
                .map_err(|_| LedgerError::Unavailable)?
                .ok_or(LedgerError::Corrupt)?;
            Ok(vec![self.decode(&row)?])
        })
    }
}

fn evidence(owner: &str) -> FrozenEvidence {
    let scope = EvidenceScope {
        owner_id: owner.into(),
        sandbox_id: SANDBOX.into(),
        window_id: "window-fixture".into(),
        from_ms: 60_000,
        to_ms: 120_000,
        rate_card_id: "rate-fixture".into(),
        rate_card_version: 1,
    };
    FrozenEvidence::freeze(scope, 120_000, &[], &[], None).unwrap()
}

fn row(evidence: &FrozenEvidence) -> Document {
    doc! {
        "schema_version":2_i64, "sandbox_id":SANDBOX, "revision":1_i64,
        "from_ms":60_000_i64, "to_ms":120_000_i64,
        "evidence":serde_json::to_string(evidence).unwrap(),
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn measured_receipt_reads_the_covering_window_and_refuses_two_rows() {
    let store = store("usage_receipt").await;
    let (legacy, indexed) = (store.collection("legacy"), store.collection("indexed"));
    legacy.insert_one(doc! {"sandbox_id":"none"}).await.unwrap();
    let expected = evidence(OWNER);
    indexed.insert_one(row(&expected)).await.unwrap();
    let ledger = Ledger(indexed.clone());
    let read = async |owner: &str, at_ms: u64, revision: Option<u64>| {
        let mut session = store.snapshot().await.unwrap();
        let query = ReceiptQuery { at_ms, revision };
        measured_receipt_at(
            &ledger,
            &legacy,
            &indexed,
            owner,
            SANDBOX,
            query,
            &mut session,
        )
        .await
    };
    assert_eq!(
        read(OWNER, 60_000, None).await.unwrap(),
        Some(expected.clone())
    );
    assert_eq!(read(OWNER, 119_999, Some(1)).await.unwrap(), Some(expected));
    assert_eq!(read(OWNER, 120_000, None).await.unwrap(), None);
    assert_eq!(read(OWNER, 60_000, Some(2)).await.unwrap(), None);
    assert_eq!(read("owner-other", 60_000, None).await.unwrap(), None);

    indexed.insert_one(row(&evidence(OWNER))).await.unwrap();
    assert_eq!(read(OWNER, 60_000, None).await, Err(LedgerError::Corrupt));
    store.db.drop().await.unwrap();
}
