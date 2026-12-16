use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::Notify;

#[tokio::test]
async fn settings_handoff_retargets_only_a_verified_refusal_before_entry() {
    let arrived = Arc::new(Notify::new());
    let resume = Arc::new(Notify::new());
    let attempts = Arc::new(AtomicUsize::new(0));
    let writes = Arc::new(AtomicUsize::new(0));
    let (store, instances) = cluster_with_middleware(2, Default::default(), |router| {
        let arrived = arrived.clone();
        let resume = resume.clone();
        let attempts = attempts.clone();
        let writes = writes.clone();
        router.layer(axum::middleware::from_fn(
            move |request: axum::extract::Request, next: axum::middleware::Next| {
                let arrived = arrived.clone();
                let resume = resume.clone();
                let attempts = attempts.clone();
                let writes = writes.clone();
                async move {
                    if !request.headers().contains_key(PROOF) || request.method() != Method::PATCH {
                        return next.run(request).await;
                    }
                    let index = attempts.fetch_add(1, Ordering::SeqCst);
                    if index == 0 {
                        arrived.notify_one();
                        resume.notified().await;
                    }
                    let response = next.run(request).await;
                    if response.status().is_success() {
                        writes.fetch_add(1, Ordering::SeqCst);
                    }
                    if index == 2 {
                        // Simulate uncertainty after the receiver has applied the PATCH.
                        return StatusCode::SERVICE_UNAVAILABLE.into_response();
                    }
                    response
                }
            },
        ))
    })
    .await;
    for instance in &instances {
        instance.relay.enable_settings_owner_routing();
    }
    let id = AgentId("agt-settings-handoff".into());
    let (owner, before) = acquire(&store, &instances, &id).await;
    let ingress = &instances[1 - owner];
    let receiver = &instances[owner].coordinator;
    let patch = |key: &str| {
        client()
            .patch(format!("{}/api/v1/agents/{id}/settings", ingress.address))
            .header("authorization", "Bearer synthetic-authorized")
            .header("idempotency-key", key)
            .header("content-type", "application/json")
            .body(r#"{"model":"synthetic"}"#)
            .send()
    };
    let release = async {
        tokio::time::timeout(Duration::from_secs(2), arrived.notified())
            .await
            .unwrap();
        receiver.handoff(&before, async { Ok(()) }).await.unwrap();
        resume.notify_one();
    };
    let (reply, ()) = tokio::join!(patch("first-change"), release);
    let reply = reply.unwrap();
    assert_eq!(reply.status(), StatusCode::OK);
    assert!(!reply.headers().contains_key(file_write::NOT_ENTERED_HEADER));
    let body = reply.json::<serde_json::Value>().await.unwrap();
    let current = store.owner(&id).await.unwrap().unwrap();
    assert!(current.token.epoch > before.token.epoch);
    assert_eq!(body["epoch"], current.token.epoch);
    assert_eq!(body["idempotency"], "first-change");
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
    assert_eq!(writes.load(Ordering::SeqCst), 1);

    let uncertain = patch("another-change").await.unwrap();
    assert_eq!(uncertain.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(attempts.load(Ordering::SeqCst), 3);
    assert_eq!(writes.load(Ordering::SeqCst), 2);
}
