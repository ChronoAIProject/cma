use async_trait::async_trait;
use cma_platform::profiles::document_encoding::ProfileDocumentInput;
use cma_platform::profiles::draft_save::{
    classify_draft_readback, execute_draft_save, DraftSavePort,
};
use cma_platform::profiles::{ProfileStoreError, ProfileVisibility};
use cma_types::SubjectId;
use mongodb::bson::{doc, Document};
use mongodb::error::{Error, Result as MongoResult};

fn require_version(row: &Document) -> Result<(), String> {
    if row.get_i64("document_schema_version").ok() == Some(7) {
        Ok(())
    } else {
        Err("validator refused schema".into())
    }
}

#[test]
fn missed_profile_draft_distinguishes_absence_stale_write_and_bad_schema() {
    assert_eq!(
        classify_draft_readback(None, |_| panic!("no row to validate")),
        Ok(ProfileStoreError::NotFound)
    );
    assert_eq!(
        classify_draft_readback(
            Some(doc! { "document_schema_version": 7_i64 }),
            require_version
        ),
        Ok(ProfileStoreError::Conflict)
    );
    assert_eq!(
        classify_draft_readback(
            Some(doc! { "document_schema_version": 8_i64 }),
            require_version
        ),
        Err(ProfileStoreError::Corrupt(
            "validator refused schema".into()
        ))
    );
}

#[derive(Debug, PartialEq)]
enum Call {
    Update { filter: Document, update: Document },
    Read(String),
}

#[derive(Default)]
struct RecordingPort {
    update: Option<MongoResult<u64>>,
    read: Option<MongoResult<Option<Document>>>,
    calls: Vec<Call>,
}

#[async_trait]
impl DraftSavePort for RecordingPort {
    async fn update(&mut self, filter: Document, update: Document) -> MongoResult<u64> {
        self.calls.push(Call::Update { filter, update });
        self.update.take().expect("unexpected draft update")
    }

    async fn read(&mut self, id: &str) -> MongoResult<Option<Document>> {
        self.calls.push(Call::Read(id.into()));
        self.read.take().expect("unexpected draft readback")
    }
}

async fn execute(port: &mut RecordingPort, expected: u64) -> Result<(), ProfileStoreError> {
    let record = doc! {
        "id": "profile-a", "owner": "owner-a", "visibility": "private",
        "uses_count": 4_i64, "created_at": "created", "name": "new",
        "description": "description", "draft": { "content": "new" },
        "draft_version": 8_i64, "updated_at": "updated",
    };
    execute_draft_save(
        port,
        expected,
        ProfileDocumentInput {
            id: "profile-a",
            owner: &SubjectId::new("owner-a"),
            kind: "agent",
            name: "new",
            description: "description",
            visibility: ProfileVisibility::Private,
            uses_count: 4,
            draft_version: 8,
            updated_at: "updated",
            retired_at: None,
            record: &record,
        },
        7,
        require_version,
    )
    .await
}

fn check_update(call: &Call) {
    let Call::Update { filter, update } = call else {
        panic!("expected draft update, got {call:?}");
    };
    assert_eq!(filter.get_str("_id").ok(), Some("profile-a"));
    assert_eq!(filter.get_i64("document_schema_version").ok(), Some(7));
    assert_eq!(filter.get_i64("draft_version").ok(), Some(7));
    assert_eq!(
        update
            .get_document("$set")
            .unwrap()
            .get_i64("draft_version")
            .ok(),
        Some(8)
    );
}

#[tokio::test]
async fn draft_save_stops_after_a_preflight_refusal_or_exactly_one_match() {
    let mut port = RecordingPort::default();
    assert_eq!(
        execute(&mut port, 8).await,
        Err(ProfileStoreError::Conflict)
    );
    assert!(port.calls.is_empty());

    port.update = Some(Ok(1));
    assert_eq!(execute(&mut port, 7).await, Ok(()));
    assert_eq!(port.calls.len(), 1);
    check_update(&port.calls[0]);
}

#[tokio::test]
async fn draft_save_reads_the_same_identity_only_after_a_missed_update() {
    for (matched, read, refusal) in [
        (0, Ok(None), ProfileStoreError::NotFound),
        (
            0,
            Ok(Some(doc! { "document_schema_version": 7_i64 })),
            ProfileStoreError::Conflict,
        ),
        (
            2,
            Ok(Some(doc! { "document_schema_version": 8_i64 })),
            ProfileStoreError::Corrupt("validator refused schema".into()),
        ),
    ] {
        let mut port = RecordingPort {
            update: Some(Ok(matched)),
            read: Some(read),
            ..RecordingPort::default()
        };
        assert_eq!(execute(&mut port, 7).await, Err(refusal));
        check_update(&port.calls[0]);
        assert_eq!(&port.calls[1..], [Call::Read("profile-a".into())]);
    }

    let failure = Error::custom("injected draft write failure");
    let detail = failure.to_string();
    let mut port = RecordingPort {
        update: Some(Err(failure)),
        ..RecordingPort::default()
    };
    assert_eq!(
        execute(&mut port, 7).await,
        Err(ProfileStoreError::Unavailable(detail))
    );
    assert_eq!(port.calls.len(), 1);
    check_update(&port.calls[0]);

    let failure = Error::custom("injected draft read failure");
    let detail = failure.to_string();
    let mut port = RecordingPort {
        update: Some(Ok(0)),
        read: Some(Err(failure)),
        ..RecordingPort::default()
    };
    assert_eq!(
        execute(&mut port, 7).await,
        Err(ProfileStoreError::Unavailable(detail))
    );
    check_update(&port.calls[0]);
    assert_eq!(&port.calls[1..], [Call::Read("profile-a".into())]);
}
