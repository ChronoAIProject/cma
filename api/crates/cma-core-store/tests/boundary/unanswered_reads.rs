//! A failed MongoDB Agent read must remain an error at both entry points.

use cma_core_store::lifecycle_execution::agents::{
    AgentListObservation, LifecycleLoadError, SandboxAgentRecords,
};
use cma_core_store::segment_response::ReadObservation;
use cma_core_store::CoreStore;
use layer2_core::sandbox::store::{PageRequest, SandboxStoreError, MAX_PAGE_SIZE};
use layer2_core::sandbox::Agent;
use layer2_core::SandboxId;
use mongodb::{bson::Document, options::ClientOptions, Client, ClientSession, Cursor, SessionCursor};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// Counts the reads that began. A read without an answer never completes.
#[derive(Default)]
struct AgentReads(AtomicUsize);

struct UnansweredRead;

impl ReadObservation for UnansweredRead {
    async fn next(
        &mut self,
        _cursor: &mut SessionCursor<Document>,
        _session: &mut ClientSession,
    ) -> mongodb::error::Result<Option<Document>> {
        panic!("the query was not answered")
    }

    fn complete(&mut self) {
        panic!("an unanswered read is not complete")
    }
}

impl AgentListObservation for UnansweredRead {
    async fn next_page_row(
        &mut self,
        _cursor: &mut Cursor<Document>,
    ) -> mongodb::error::Result<Option<Document>> {
        panic!("the query was not answered")
    }
}

impl SandboxAgentRecords for AgentReads {
    type Observation = UnansweredRead;

    fn observe_agents(&self, collection: &str) -> UnansweredRead {
        assert_eq!(collection, "agents");
        self.0.fetch_add(1, Ordering::Relaxed);
        UnansweredRead
    }

    fn decode_agent(&self, _row: &Document) -> Result<Agent, SandboxStoreError> {
        panic!("no Agent row was read")
    }
}

#[tokio::test]
async fn an_unread_agent_list_is_not_an_empty_one() {
    let mut options = ClientOptions::parse("mongodb://127.0.0.1:1").await.unwrap();
    options.server_selection_timeout = Some(Duration::from_millis(20));
    let client = Client::with_options(options).unwrap();
    let store = CoreStore::new(client.database("cma"));
    let mut session = client.start_session().await.unwrap();
    let records = AgentReads::default();
    let id = SandboxId("sandbox".into());
    // An invalid page size is refused before the read is counted.
    for limit in [0, MAX_PAGE_SIZE + 1] {
        let page = PageRequest {
            cursor: None,
            limit,
        };
        assert!(matches!(
            store.sandbox_agent_page(&records, &id, &page).await,
            Err(SandboxStoreError::InvalidPage)
        ));
    }
    assert_eq!(records.0.load(Ordering::Relaxed), 0);
    let page = PageRequest {
        cursor: Some("agent".into()),
        limit: MAX_PAGE_SIZE,
    };
    assert!(matches!(
        store.sandbox_agent_page(&records, &id, &page).await,
        Err(SandboxStoreError::Unavailable(_))
    ));
    assert!(matches!(
        store.load_sandbox_agents(&records, &id, &mut session).await,
        Err(LifecycleLoadError::Driver(_))
    ));
    assert_eq!(records.0.load(Ordering::Relaxed), 2);
}
