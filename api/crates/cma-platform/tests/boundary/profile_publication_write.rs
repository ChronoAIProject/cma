use async_trait::async_trait;
use cma_platform::profiles::publication_write::{
    execute_publication_write, PublicationSchema, PublicationWritePort, PublishError,
};
use cma_platform::profiles::store::ProfileStoreError;
use mongodb::{
    bson::{doc, Bson, Document},
    error::{Error, Result as MongoResult},
};

#[derive(Debug, PartialEq)]
enum Call {
    Update { filter: Document, update: Document },
    Exists(String),
}

struct RecordingPort {
    update: Option<MongoResult<Option<Document>>>,
    exists: Option<MongoResult<bool>>,
    calls: Vec<Call>,
}

impl RecordingPort {
    fn new(update: MongoResult<Option<Document>>, exists: Option<MongoResult<bool>>) -> Self {
        Self {
            update: Some(update),
            exists,
            calls: Vec::new(),
        }
    }
}

#[async_trait]
impl PublicationWritePort for RecordingPort {
    async fn update(
        &mut self,
        filter: Document,
        update: Document,
    ) -> MongoResult<Option<Document>> {
        self.calls.push(Call::Update { filter, update });
        self.update.take().expect("unexpected second write")
    }

    async fn exists(&mut self, id: &str) -> MongoResult<bool> {
        self.calls.push(Call::Exists(id.into()));
        self.exists.take().expect("unexpected existence lookup")
    }
}

fn require_version(row: &Document) -> Result<(), String> {
    if row.get_i64("document_schema_version").ok() == Some(7) {
        Ok(())
    } else {
        Err("schema validator refused".into())
    }
}

async fn execute(
    port: &mut RecordingPort,
    expected: u64,
    initial_only: bool,
) -> Result<(Document, u32), PublishError> {
    execute_publication_write(
        port,
        PublicationSchema {
            version: 7,
            require_version,
        },
        "profile-a",
        expected,
        "2026-01-01T00:00:00Z",
        initial_only,
    )
    .await
}

fn expected_update(expected: i64, initial_only: bool) -> Call {
    let mut filter = doc! {
        "_id": "profile-a",
        "document_schema_version": 7_i64,
        "draft_version": expected,
        "retired_at": Bson::Null,
        "account_erasure_fenced": { "$ne": true },
    };
    if initial_only {
        filter.insert("last_revision", 0_i64);
    }
    Call::Update {
        filter,
        update: doc! {
            "$inc": { "last_revision": 1_i64 },
            "$set": { "latest_published_at": "2026-01-01T00:00:00Z" },
        },
    }
}

#[tokio::test]
async fn publication_write_pins_initial_guard_and_after_image() {
    let row = doc! {
        "_id": "profile-a",
        "document_schema_version": 7_i64,
        "last_revision": 4_294_967_295_i64,
        "extra": "after-image",
    };
    for initial_only in [false, true] {
        let mut port = RecordingPort::new(Ok(Some(row.clone())), None);
        assert_eq!(
            execute(&mut port, i64::MAX as u64, initial_only)
                .await
                .unwrap(),
            (row.clone(), u32::MAX)
        );
        assert_eq!(port.calls, [expected_update(i64::MAX, initial_only)]);
    }

    let mut port = RecordingPort::new(Ok(None), None);
    let refused = execute(&mut port, i64::MAX as u64 + 1, false).await;
    assert!(
        matches!(refused, Err(PublishError::Domain(ProfileStoreError::Corrupt(detail)))
        if detail == "expected profile draft version exceeds the BSON integer range")
    );
    assert!(port.calls.is_empty());
}

#[tokio::test]
async fn publication_write_reads_existence_only_after_a_write_miss() {
    for (exists, expected) in [
        (false, ProfileStoreError::NotFound),
        (true, ProfileStoreError::Conflict),
    ] {
        let mut port = RecordingPort::new(Ok(None), Some(Ok(exists)));
        let refused = execute(&mut port, 2, false).await;
        assert!(matches!(refused, Err(PublishError::Domain(error)) if error == expected));
        assert_eq!(
            port.calls,
            [expected_update(2, false), Call::Exists("profile-a".into())]
        );
    }

    let driver = Error::custom("injected driver write error");
    let detail = driver.to_string();
    let mut port = RecordingPort::new(Err(driver), None);
    let refused = execute(&mut port, 2, false).await;
    assert!(matches!(refused, Err(PublishError::Driver(error)) if error.to_string() == detail));
    assert_eq!(port.calls, [expected_update(2, false)]);

    let driver = Error::custom("injected driver lookup error");
    let detail = driver.to_string();
    let mut port = RecordingPort::new(Ok(None), Some(Err(driver)));
    let refused = execute(&mut port, 2, false).await;
    assert!(matches!(refused, Err(PublishError::Driver(error)) if error.to_string() == detail));
    assert_eq!(
        port.calls,
        [expected_update(2, false), Call::Exists("profile-a".into())]
    );
}

#[tokio::test]
async fn publication_write_checks_schema_before_revision_and_preserves_refusals() {
    let mut bad_schema =
        RecordingPort::new(Ok(Some(doc! { "document_schema_version": 8_i64 })), None);
    let refused = execute(&mut bad_schema, 1, false).await;
    assert!(
        matches!(refused, Err(PublishError::Domain(ProfileStoreError::Corrupt(detail)))
        if detail == "schema validator refused")
    );
    assert_eq!(bad_schema.calls, [expected_update(1, false)]);

    for (revision, expected) in [
        (
            -1_i64,
            ProfileStoreError::Corrupt("profile revision must not be negative".into()),
        ),
        (4_294_967_296_i64, ProfileStoreError::Conflict),
    ] {
        let row = doc! { "document_schema_version": 7_i64, "last_revision": revision };
        let mut port = RecordingPort::new(Ok(Some(row)), None);
        let refused = execute(&mut port, 1, true).await;
        assert!(matches!(refused, Err(PublishError::Domain(error)) if error == expected));
        assert_eq!(port.calls, [expected_update(1, true)]);
    }

    let row = doc! { "document_schema_version": 7_i64, "last_revision": 1_i32 };
    let mut wrong_integer_type = RecordingPort::new(Ok(Some(row)), None);
    let refused = execute(&mut wrong_integer_type, 1, false).await;
    let Err(PublishError::Domain(ProfileStoreError::Corrupt(detail))) = refused else {
        panic!("expected a corrupt revision, got {refused:?}");
    };
    assert_eq!(
        detail,
        "BSON error at key \"last_revision\". Kind: An error occurred when attempting to access a document value: expected type Int64, got type Int32."
    );
    assert_eq!(wrong_integer_type.calls, [expected_update(1, false)]);

    for revision in [0, u32::MAX] {
        let row = doc! { "document_schema_version": 7_i64, "last_revision": i64::from(revision) };
        let mut port = RecordingPort::new(Ok(Some(row.clone())), None);
        assert_eq!(execute(&mut port, 1, false).await.unwrap(), (row, revision));
        assert_eq!(port.calls, [expected_update(1, false)]);
    }
}
