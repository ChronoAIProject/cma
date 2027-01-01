use std::sync::Mutex;

use cma_sandbox_ops::{
    outbox_prepared_home::*, outbox_prepared_home_rules::*, outbox_stored_fields::StoredFieldError,
};
use cma_types::CompensationDebtKind;
use mongodb::bson::{doc, Document};

struct Recorder {
    events: Mutex<Vec<&'static str>>,
    existing: Option<Document>,
    matched: u64,
    adopted: bool,
    reservation: Option<&'static str>,
}

impl Default for Recorder {
    fn default() -> Self {
        Self {
            events: Mutex::default(),
            existing: None,
            matched: 1,
            adopted: false,
            reservation: None,
        }
    }
}

impl Recorder {
    fn record(&self, name: &'static str) {
        self.events.lock().unwrap().push(name);
    }
}

type Failure = &'static str;

#[async_trait::async_trait]
impl PreparedHomeReleasePort for Recorder {
    type Error = Failure;
    type Home = Document;
    type Target = String;
    type Transaction = u8;
    type InsertOutcome = u64;

    fn released(&self, home: &Document) -> (bool, Option<bool>) {
        self.record("release");
        (
            home.get_bool("released").unwrap_or(false),
            home.get_bool("cleaned").ok(),
        )
    }

    fn target(&self, home: &Document) -> Option<String> {
        self.record("target");
        home.get_str("allocation").ok().map(str::to_owned)
    }

    async fn upsert(
        &self,
        tx: &mut u8,
        origin: PreparedHomeOrigin<'_>,
        target: String,
        now_ms: i64,
    ) -> Result<u64, Failure> {
        assert_eq!(*tx, 8);
        assert_eq!(origin.operation, "retire-prepared:sbx");
        assert_eq!(origin.sandbox, "sbx");
        assert_eq!((origin.admitted, origin.write), (1, 1));
        assert_eq!(target, "pool");
        assert_eq!(now_ms, 17);
        self.record("upsert");
        Ok(7)
    }

    fn prepare_settlement(
        &self,
        origin: PreparedHomeOrigin<'_>,
        target: String,
        now_ms: i64,
    ) -> Result<PreparedSettlementWrite, Failure> {
        self.record("prepare");
        assert_eq!(origin.operation, "retire-prepared:sbx");
        assert_eq!(target, "pool");
        assert_eq!(now_ms, 17);
        Ok(PreparedSettlementWrite {
            kind: CompensationDebtKind::HomeStorageRelease,
            key: "key".into(),
            envelope: doc! {"_id":"key","payload":"original","source_guard":null},
            settlement: doc! {"at_ms":now_ms,"evidence_id":"evidence"},
        })
    }

    async fn read_debt(&self, tx: &mut u8, key: &str) -> Result<Option<Document>, Failure> {
        assert_eq!(*tx, 8);
        assert_eq!(key, "key");
        self.record("read");
        Ok(self.existing.clone())
    }

    async fn settle_pending(
        &self,
        tx: &mut u8,
        write: PreparedSettlementWrite,
    ) -> Result<u64, Failure> {
        assert_eq!(*tx, 8);
        assert_eq!(write.key, "key");
        assert_eq!(write.kind, CompensationDebtKind::HomeStorageRelease);
        assert_eq!(
            write.settlement,
            doc! {"at_ms":17_i64,"evidence_id":"evidence"}
        );
        self.record("update");
        Ok(self.matched)
    }

    async fn insert_settled(
        &self,
        tx: &mut u8,
        write: PreparedSettlementWrite,
        now_ms: i64,
    ) -> Result<(), Failure> {
        assert_eq!(*tx, 8);
        assert_eq!(
            write.envelope,
            doc! {"_id":"key","payload":"original","source_guard":null}
        );
        assert_eq!(
            write.settlement,
            doc! {"at_ms":now_ms,"evidence_id":"evidence"}
        );
        self.record("insert");
        Ok(())
    }

    async fn adopted(&self, sandbox: &str) -> Result<bool, Failure> {
        self.record("adopted");
        assert_eq!(sandbox, "sbx");
        Ok(self.adopted)
    }

    async fn reservation_state(&self, sandbox: &str) -> Result<Option<String>, Failure> {
        self.record("reservation");
        assert_eq!(sandbox, "sbx");
        Ok(self.reservation.map(str::to_owned))
    }

    fn invalid_unreleased(&self) -> Failure {
        "unreleased"
    }
    fn stored_field_error(&self, error: StoredFieldError) -> Failure {
        match error {
            StoredFieldError::Invalid(message) => message,
            _ => panic!("unexpected field error"),
        }
    }
    fn duplicate(&self) -> Failure {
        "conflict"
    }
    fn superseded(&self) -> Failure {
        "superseded"
    }
}

#[tokio::test]
async fn prepared_home_admission_reads_only_the_original_home() {
    let request = String::from("request");
    let receipt = String::from("receipt");
    for (native, allocation) in [(false, None), (true, None), (true, Some("instance"))] {
        let evidence = PreparedHomeReceipt {
            receipt: &receipt,
            native: native.then_some(PreparedHomeNative {
                allocation,
                uid: "sandbox-uid",
            }),
        };
        let selected = prepared_home_target(&request, Some(evidence));
        assert_eq!(
            selected.as_ref().map(|target| target.allocation),
            allocation
        );
        if let Some(target) = selected {
            assert!(std::ptr::eq(target.request, &request));
            assert!(std::ptr::eq(target.receipt, &receipt));
            assert_eq!(target.uid, "sandbox-uid");
        }
    }

    let port = Recorder::default();
    let mut tx = 8;
    for (row, expected) in [
        (doc! {}, None),
        (doc! {"record":{"payload":{"home":null}}}, None),
        (doc! {"record":{"payload":{"home":{"other":"value"}}}}, None),
        (
            doc! {"record":{"payload":{"home":{"allocation":"pool"}}}},
            Some(7),
        ),
    ] {
        assert_eq!(
            upsert_prepared_home_from_doc(&port, &mut tx, "sbx", &row, 17).await,
            Ok(expected),
        );
    }
    assert_eq!(
        port.events.into_inner().unwrap(),
        ["target", "target", "upsert"]
    );
}

#[tokio::test]
async fn prepared_home_settlement_preserves_identity_and_write_order() {
    let settle = |existing, matched, home: Document| async move {
        let port = Recorder {
            existing,
            matched,
            ..Recorder::default()
        };
        let mut tx = 8;
        let outcome = settle_prepared_home(&port, &mut tx, "sbx", &home, 17).await;
        (outcome, port.events.into_inner().unwrap())
    };
    let home = doc! {"allocation":"pool","released":true,"cleaned":true};
    let row = |status| doc! {"_id":"key","payload":"original","source_guard":null,"status":status};
    let read = vec!["release", "target", "prepare", "read"];
    assert_eq!(
        settle(None, 0, doc! {"released":true, "cleaned":false}).await,
        (Err("unreleased"), vec!["release"])
    );
    assert_eq!(
        settle(None, 0, doc! {"released":true}).await,
        (Ok(()), vec!["release", "target"])
    );
    let wrong = doc! {"_id":"key", "payload":"foreign", "source_guard":null, "status":42};
    assert_eq!(
        settle(Some(wrong), 1, home.clone()).await,
        (Err("conflict"), read.clone())
    );
    for (state, expected) in [
        ("settled", Ok(())),
        ("dead_letter", Err("superseded")),
        ("guard_pending", Err("superseded")),
        ("other", Err("stored status")),
    ] {
        assert_eq!(
            settle(Some(row(state)), 1, home.clone()).await,
            (expected, read.clone())
        );
    }
    for count in [0, 1, 2] {
        let (outcome, calls) = settle(Some(row("pending")), count, home.clone()).await;
        assert_eq!(
            outcome,
            if count == 1 {
                Ok(())
            } else {
                Err("superseded")
            }
        );
        assert_eq!(calls, ["release", "target", "prepare", "read", "update"]);
    }
    let (outcome, calls) = settle(None, 1, home).await;
    assert_eq!(outcome, Ok(()));
    assert_eq!(calls, ["release", "target", "prepare", "read", "insert"]);
}

#[tokio::test]
async fn prepared_home_adoption_precedes_the_allocation_fence() {
    for (adopted, state, expected) in [
        (true, Some("retired"), PreparedAllocationFence::Open),
        (false, None, PreparedAllocationFence::Missing),
        (false, Some("retired"), PreparedAllocationFence::Fenced),
        (false, Some("retiring"), PreparedAllocationFence::Fenced),
        (false, Some("retiring "), PreparedAllocationFence::Open),
        (false, Some("ready"), PreparedAllocationFence::Open),
    ] {
        let port = Recorder {
            adopted,
            reservation: state,
            ..Recorder::default()
        };
        assert_eq!(
            prepared_home_allocation_fence(&port, "sbx").await,
            Ok(expected)
        );
        let calls = port.events.into_inner().unwrap();
        if adopted {
            assert_eq!(calls, ["adopted"]);
        } else {
            assert_eq!(calls, ["adopted", "reservation"]);
        }
    }
}
