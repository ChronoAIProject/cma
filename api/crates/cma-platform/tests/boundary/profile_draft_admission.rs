use cma_kit_mongo::transactions::CommitResolution;
use cma_platform::{
    profiles::draft_admission::{transact_in, DraftAdmissionPort, Error},
    rules::draft_transaction_conflict,
};
use mongodb::{
    bson::{doc, Document},
    error::Error as MongoError,
};

struct RecordingTransaction {
    calls: Vec<&'static str>,
    pins: mongodb::error::Result<bool>,
    mutation: mongodb::error::Result<Option<Document>>,
    terminal: CommitResolution<MongoError>,
}

#[async_trait::async_trait]
impl DraftAdmissionPort for RecordingTransaction {
    async fn start(&mut self) -> mongodb::error::Result<()> {
        self.calls.push("start");
        Ok(())
    }

    async fn read_pins(&mut self) -> mongodb::error::Result<bool> {
        self.calls.push("pins");
        self.pins.clone()
    }

    async fn apply(&mut self) -> mongodb::error::Result<Option<Document>> {
        self.calls.push("apply");
        self.mutation.clone()
    }

    async fn abort(&mut self) {
        self.calls.push("abort");
    }

    async fn commit(&mut self) -> CommitResolution<MongoError> {
        self.calls.push("commit");
        std::mem::replace(&mut self.terminal, CommitResolution::Committed)
    }

    async fn retire_failed_commit(&mut self) {
        self.calls.push("retire");
    }
}

#[tokio::test]
async fn draft_admission_preserves_the_first_refusal_and_terminal_order() {
    let output = doc! {"_id": "fixture"};
    let mut transaction = RecordingTransaction {
        calls: Vec::new(),
        pins: Ok(false),
        mutation: Ok(Some(output.clone())),
        terminal: CommitResolution::Committed,
    };
    assert!(matches!(
        transact_in(&mut transaction).await,
        Err(Error::ReferenceUnavailable)
    ));
    assert_eq!(transaction.calls, ["start", "pins", "abort"]);

    transaction.calls.clear();
    transaction.pins = Err(MongoError::custom("fixture pin read"));
    assert!(matches!(
        transact_in(&mut transaction).await,
        Err(Error::Driver(_))
    ));
    assert_eq!(transaction.calls, ["start", "pins", "abort"]);

    transaction.calls.clear();
    transaction.pins = Ok(true);
    transaction.mutation = Ok(None);
    assert_eq!(transact_in(&mut transaction).await.unwrap(), None);
    assert_eq!(transaction.calls, ["start", "pins", "apply", "abort"]);

    transaction.calls.clear();
    transaction.mutation = Ok(Some(output.clone()));
    transaction.terminal = CommitResolution::Unknown(MongoError::custom("fixture commit"));
    assert!(matches!(
        transact_in(&mut transaction).await,
        Err(Error::Driver(_))
    ));
    assert_eq!(
        transaction.calls,
        ["start", "pins", "apply", "commit", "retire"]
    );

    transaction.calls.clear();
    assert_eq!(transact_in(&mut transaction).await.unwrap(), Some(output));
    assert_eq!(transaction.calls, ["start", "pins", "apply", "commit"]);
}

#[test]
fn draft_transaction_conflicts_keep_exact_commit_label_and_command_code() {
    assert!(draft_transaction_conflict(true, None));
    assert!(draft_transaction_conflict(true, Some(121)));
    assert!(draft_transaction_conflict(false, Some(112)));
    assert!(!draft_transaction_conflict(false, Some(11000)));
    assert!(!draft_transaction_conflict(false, None));
}
