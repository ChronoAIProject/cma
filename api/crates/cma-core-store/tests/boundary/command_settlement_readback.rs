use std::cell::RefCell;

use cma_core_store::command_settlement_readback::{
    fetch_in_order, read,
    rules::{settled_readback_matches, CausalSession, PrimaryMajorityRead},
};
use layer2_core::sandbox::agent_io::AdmittedAgentCommand;
use mongodb::{
    bson::{doc, Document},
    Client, Collection,
};

#[test]
fn majority_readback_requires_exact_receipt_dispatch_and_terminal_status() {
    assert!(settled_readback_matches(true, 7, 7, true, true));
    assert!(settled_readback_matches(true, 8, 7, true, true));
    assert!(!settled_readback_matches(false, 7, 7, true, true));
    assert!(!settled_readback_matches(true, 6, 7, true, true));
    assert!(!settled_readback_matches(true, 7, 7, false, true));
    assert!(!settled_readback_matches(true, 7, 7, true, false));
}

#[tokio::test]
async fn starts_causal_session_before_reading_the_same_command() {
    let observed = RefCell::new(Vec::new());
    let log = &observed;
    let row = fetch_in_order(
        "cmd_recorded",
        |CausalSession| async {
            observed.borrow_mut().push("causal");
            Ok::<_, &'static str>(42u64)
        },
        |session, PrimaryMajorityRead { command_id }| {
            log.borrow_mut().push("majority");
            assert_eq!(session, 42);
            assert_eq!(command_id, "cmd_recorded");
            let query = doc! {"_id":command_id};
            async move { Ok(Some(query)) }
        },
    )
    .await
    .unwrap();
    assert_eq!(row, Some(doc! {"_id":"cmd_recorded"}));
    assert_eq!(observed.into_inner(), ["causal", "majority"]);

    let refused = fetch_in_order(
        "cmd_recorded",
        |CausalSession| async { Err::<u64, _>("session unavailable") },
        |_, _| async { panic!("read attempted without a session") },
    )
    .await;
    assert_eq!(refused, Err("session unavailable"));
}

// The worker awaits this in a boxed Send future that borrows its store and command.
#[test]
fn readback_keeps_the_worker_future_send() {
    fn asserted_send<T: Send>(_: T) {}

    fn worker<'a>(
        client: &'a Client,
        collection: &'a Collection<Document>,
        command: &'a AdmittedAgentCommand,
    ) -> impl std::future::Future<Output = ()> + Send + 'a {
        async move {
            let _ = read(client, collection, command, None, 1).await;
        }
    }

    let _ = |client: &Client, collection: &Collection<Document>, command: &AdmittedAgentCommand| {
        asserted_send(worker(client, collection, command));
    };
}
