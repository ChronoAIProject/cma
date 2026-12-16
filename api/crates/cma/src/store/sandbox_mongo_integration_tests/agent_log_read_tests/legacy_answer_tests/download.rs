use super::*;
use layer2_core::sandbox::answer_deliverables::DeliverableReference;
use std::sync::atomic::AtomicBool;

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn download_returns_original_bytes_after_a_metadata_write_at_the_answer_snapshot() {
    let fixture = Fixture::new(8, 1, 8).await;
    let armed = Arc::new(AtomicBool::new(false));
    let gate = armed.clone();
    let writer = fixture.store.clone();
    let original = fixture.agent.clone();
    let reader = monitored_client(EventHandler::async_callback(move |event| {
        let at_snapshot = matches!(event, CommandEvent::Started(ref event)
            if event.command.get_str("find").ok() == Some(AGENTS)
                && event.command.get_document("filter").and_then(|f| f.get_str("_id")).ok() == Some(original.id.as_str())
                && event.command.get_document("readConcern").and_then(|r| r.get_str("level")).ok() == Some("snapshot"));
        let write = at_snapshot && gate.swap(false, Ordering::SeqCst);
        let writer = writer.clone();
        let mut revised = original.clone();
        Box::pin(async move {
            if write {
                let previous = revised.revision;
                revised.revision += 1;
                writer.save_agent(previous, revised).await.unwrap();
            }
        })
    }))
    .await;
    let store = Arc::new(
        MongoSandboxStore::open(&reader, &fixture.name)
            .await
            .unwrap(),
    );
    let access = Arc::new(ResourceAccessService::new(
        store.clone(),
        Arc::new(PersonalAuthority),
    ));
    let artifacts = AgentArtifactService::new(store.clone(), access);
    let reads = AgentReadService::new(
        store,
        Arc::new(crate::projections::UnavailableSandboxResources),
    );
    let router = layer1_public::rest::answer_deliverables_router(AnswerDeliverableService::new(
        reads, artifacts,
    ));
    let reference: DeliverableReference =
        serde_json::from_value(fixture.reference.clone()).unwrap();
    let uri = format!(
        "/api/v1/agents/{}/answers/event:{}/deliverables/{}/download",
        fixture.agent.id,
        fixture.answer,
        reference.id().unwrap()
    );
    let mut request = Request::get(uri).body(Body::empty()).unwrap();
    request
        .extensions_mut()
        .insert(layer1_public::AuthenticatedSubject(
            fixture.agent.owner.clone(),
        ));
    request
        .extensions_mut()
        .insert(Authorization::new([Capability::UseOwnSandboxes]));
    armed.store(true, Ordering::SeqCst);
    let response = router.oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
    assert!(!armed.load(Ordering::SeqCst));
    assert_eq!(
        fixture
            .store
            .get_agent(&fixture.agent.id)
            .await
            .unwrap()
            .unwrap()
            .revision,
        fixture.agent.revision + 1
    );
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    assert_eq!(&bytes[..], b"abc");
    fixture.cleanup().await;
}
