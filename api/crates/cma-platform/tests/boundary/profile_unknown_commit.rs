use async_trait::async_trait;
use cma_platform::profiles::{
    mongo_profiles::{read_unknown_commit, UnknownCommitRead},
    ProfileStoreError,
};
use mongodb::bson::{doc, Document};
use std::time::Duration;

#[derive(Debug, PartialEq, Eq)]
enum Call {
    StartMajority,
    Read(Document, Duration),
    Abort,
}

struct RecordingRead {
    calls: Vec<Call>,
    start: Result<(), ProfileStoreError>,
    row: Result<Option<Document>, ProfileStoreError>,
}

#[async_trait]
impl UnknownCommitRead for RecordingRead {
    async fn start_majority(&mut self) -> Result<(), ProfileStoreError> {
        self.calls.push(Call::StartMajority);
        self.start.clone()
    }

    async fn read_exact(
        &mut self,
        filter: Document,
        max_time: Duration,
    ) -> Result<Option<Document>, ProfileStoreError> {
        self.calls.push(Call::Read(filter, max_time));
        self.row.clone()
    }

    async fn abort(&mut self) {
        self.calls.push(Call::Abort);
    }
}

#[tokio::test]
async fn unknown_commit_read_aborts_after_exact_bounded_read_and_preserves_the_outcome() {
    let filter = doc! { "profile_id": "agp_example", "revision": 1_i64 };
    for row in [
        Ok(Some(doc! { "revision": 1_i64 })),
        Ok(None),
        Err(ProfileStoreError::Unavailable("read failed".into())),
    ] {
        let mut port = RecordingRead {
            calls: Vec::new(),
            start: Ok(()),
            row: row.clone(),
        };
        assert_eq!(read_unknown_commit(&mut port, filter.clone()).await, row);
        assert_eq!(
            port.calls,
            [
                Call::StartMajority,
                Call::Read(filter.clone(), Duration::from_secs(5)),
                Call::Abort
            ]
        );
    }
}

#[tokio::test]
async fn unknown_commit_read_stops_when_starting_the_majority_transaction_fails() {
    let refusal = ProfileStoreError::Unavailable("cannot start majority read".into());
    let mut port = RecordingRead {
        calls: Vec::new(),
        start: Err(refusal.clone()),
        row: Ok(None),
    };
    assert_eq!(
        read_unknown_commit(&mut port, doc! {"_id": "agp_example"}).await,
        Err(refusal)
    );
    assert_eq!(port.calls, [Call::StartMajority]);
}
