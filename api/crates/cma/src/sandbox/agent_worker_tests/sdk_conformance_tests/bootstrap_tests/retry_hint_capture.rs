use super::*;
use crate::sandbox::ownership_retry_hint::AdvisoryDecision;
use mongodb::{
    bson::Bson,
    event::{command::CommandEvent, EventHandler},
    options::ClientOptions,
};
use std::sync::atomic::{AtomicUsize, Ordering};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn bootstrap_workspace_wait_skips_all_retry_hint_reads() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable local Mongo required");
    assert!(uri.starts_with("mongodb://127.0.0.1:") || uri.starts_with("mongodb://localhost:"));
    let workspace_reads = Arc::new(AtomicUsize::new(0));
    let hint_reads = Arc::new(AtomicUsize::new(0));
    let mut options = ClientOptions::parse(uri).await.unwrap();
    options.command_event_handler = Some(EventHandler::callback({
        let workspace_reads = workspace_reads.clone();
        let hint_reads = hint_reads.clone();
        move |event| {
            let CommandEvent::Started(event) = event else {
                return;
            };
            if event.command.get_str("find").ok() == Some("workspaces")
                && event.command.contains_key("autocommit")
            {
                workspace_reads.fetch_add(1, Ordering::SeqCst);
            }
            if event.command.get_array("pipeline").is_ok_and(|pipeline| {
                pipeline.iter().filter_map(Bson::as_document).any(|stage| {
                    stage
                        .get_document("$set")
                        .is_ok_and(|fields| fields.contains_key("_ownership_retry_now"))
                })
            }) {
                hint_reads.fetch_add(1, Ordering::SeqCst);
            }
        }
    }));
    let fixture =
        claims::ScopedBootstrap::with_retry_hints(mongodb::Client::with_options(options).unwrap())
            .await;
    let h = &fixture.bootstrap.harness;
    let agent = fixture.bootstrap.admit(None).await;
    fixture.bootstrap.activate_sandbox().await;
    let pending = h.stored(&agent.id).await;
    assert_eq!(pending.status, AgentStatus::Starting);
    assert!(pending.has_no_runtime_effects());
    assert_eq!(
        pending.operation_lease().unwrap().op_kind,
        layer2_core::sandbox::lifecycle::MajorOpKind::StartAgent
    );

    // Exercise the same store query to confirm the monitor detects hint reads.
    let hints = h.store.ownership_retry_hints().unwrap();
    let prior_hints = hint_reads.load(Ordering::SeqCst);
    assert_eq!(hints.preflight(&agent.id).await, AdvisoryDecision::Proceed);
    let before_hints = hint_reads.load(Ordering::SeqCst);
    assert_eq!(before_hints, prior_hints + 1);

    let before_workspace = workspace_reads.load(Ordering::SeqCst);
    let before_requests = h.backend.requests().await.len();
    assert!(!h
        .worker
        .run_one(&agent.id, SystemTime::now())
        .await
        .unwrap());
    assert!(workspace_reads.load(Ordering::SeqCst) > before_workspace);
    assert_eq!(hint_reads.load(Ordering::SeqCst), before_hints);
    assert_eq!(h.stored(&agent.id).await, pending);
    assert_eq!(h.backend.requests().await.len(), before_requests);
    fixture.database.drop().await.unwrap();
}
