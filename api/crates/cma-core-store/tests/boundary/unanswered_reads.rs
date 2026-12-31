//! A failed MongoDB Agent read must remain an error at both entry points.

use cma_core_store::lifecycle_execution::agent_rules::decoded_rows;
use cma_core_store::lifecycle_execution::agents::LifecycleLoadError;
use cma_core_store::segment_response::ReadObservation;
use cma_core_store::CoreStore;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::{PageRequest, SandboxStoreError, MAX_PAGE_SIZE};
use layer2_core::sandbox::Agent;
use layer2_core::SandboxId;
use mongodb::{
    bson::Document, options::ClientOptions, Client, ClientSession, Cursor, SessionCursor,
};
use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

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

fn unanswered_row<'a>(
    _read: &'a mut UnansweredRead,
    _cursor: &'a mut Cursor<Document>,
) -> BoxFuture<'a, mongodb::error::Result<Option<Document>>> {
    panic!("the query was not answered")
}

#[tokio::test]
async fn an_unread_agent_list_is_not_an_empty_one() {
    let mut options = ClientOptions::parse("mongodb://127.0.0.1:1").await.unwrap();
    options.server_selection_timeout = Some(Duration::from_millis(20));
    let client = Client::with_options(options).unwrap();
    let store = CoreStore::new(client.database("cma"));
    let mut session = client.start_session().await.unwrap();
    // Counts the reads that began. A read without an answer never completes.
    let reads = AtomicUsize::new(0);
    let observe = |collection: &str| {
        assert_eq!(collection, "agents");
        reads.fetch_add(1, Ordering::Relaxed);
        UnansweredRead
    };
    let decode_agent =
        |_: &Document| -> Result<Agent, SandboxStoreError> { panic!("no Agent row was read") };
    let id = SandboxId("sandbox".into());
    // An invalid page size is refused before the read is counted.
    for limit in [0, MAX_PAGE_SIZE + 1] {
        let page = PageRequest {
            cursor: None,
            limit,
        };
        assert!(matches!(
            store
                .sandbox_agent_page(&id, &page, observe, unanswered_row, decode_agent)
                .await,
            Err(SandboxStoreError::InvalidPage)
        ));
    }
    assert_eq!(reads.load(Ordering::Relaxed), 0);
    let page = PageRequest {
        cursor: Some("agent".into()),
        limit: MAX_PAGE_SIZE,
    };
    assert!(matches!(
        store
            .sandbox_agent_page(&id, &page, observe, unanswered_row, decode_agent)
            .await,
        Err(SandboxStoreError::Unavailable(_))
    ));
    assert!(matches!(
        store
            .load_sandbox_agents(&id, &mut session, observe, decode_agent)
            .await,
        Err(LifecycleLoadError::Driver(_))
    ));
    assert_eq!(reads.load(Ordering::Relaxed), 2);
}

#[test]
fn a_list_holds_every_row_or_none() {
    let read = Cell::new(0);
    let decode = |row: &i32| {
        read.set(read.get() + 1);
        if *row < 0 {
            Err(*row)
        } else {
            Ok(row * 10)
        }
    };
    assert_eq!(decoded_rows(&[], decode), Ok(vec![]));
    assert_eq!(decoded_rows(&[1, 2, 3], decode), Ok(vec![10, 20, 30]));
    assert_eq!(read.replace(0), 3);
    // The first row that cannot be read ends the list.
    assert_eq!(decoded_rows(&[1, -2, -3, 4], decode), Err(-2));
    assert_eq!(read.get(), 2);
}
