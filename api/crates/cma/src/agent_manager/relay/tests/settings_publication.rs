use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::time::{timeout, Instant};

#[tokio::test]
async fn settings_owner_can_return_after_ten_seconds_without_losing_or_repeating_the_write() {
    let writes = Arc::new(AtomicUsize::new(0));
    let (store, instances) = cluster_with_middleware(2, Default::default(), |router| {
        let writes = writes.clone();
        router.layer(axum::middleware::from_fn(
            move |request: axum::extract::Request, next: axum::middleware::Next| {
                let writes = writes.clone();
                async move {
                    let receiver =
                        request.method() == Method::PATCH && request.headers().contains_key(PROOF);
                    let response = next.run(request).await;
                    if receiver && response.status() == StatusCode::OK {
                        writes.fetch_add(1, Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_secs(11)).await;
                    }
                    response
                }
            },
        ))
    })
    .await;
    for node in &instances {
        node.relay.enable_settings_owner_routing();
    }
    let id = AgentId("agt-settings-slow-receipt".into());
    let (owner, grant) = acquire(&store, &instances, &id).await;
    let peer = &instances[1 - owner];
    let response = client()
        .patch(format!("{}/api/v1/agents/{id}/settings", peer.address))
        .header("authorization", "Bearer synthetic-authorized")
        .header("idempotency-key", "single-delayed-setting")
        .header("content-type", "application/json")
        .body(r#"{"model":"synthetic"}"#)
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .unwrap();
    assert_eq!(writes.load(Ordering::SeqCst), 1);
    assert_eq!(response.status(), StatusCode::OK);
    let result = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(result["epoch"], grant.token.epoch);
    assert_eq!(result["idempotency"], "single-delayed-setting");
}

#[tokio::test]
async fn settings_claim_refusal_waits_for_an_exact_committed_owner_before_patching() {
    let invitations = Arc::new(AtomicUsize::new(0));
    let mutations = Arc::new(AtomicUsize::new(0));
    let (store, instances) = cluster_with_middleware(5, Default::default(), |router| {
        let invitations = invitations.clone();
        let mutations = mutations.clone();
        router.layer(axum::middleware::from_fn(
            move |request: axum::extract::Request, next: axum::middleware::Next| {
                let invitations = invitations.clone();
                let mutations = mutations.clone();
                async move {
                    if request.method() == Method::HEAD {
                        invitations.fetch_add(1, Ordering::SeqCst);
                        return StatusCode::SERVICE_UNAVAILABLE.into_response();
                    }
                    let patch = request.method() == Method::PATCH;
                    let response = next.run(request).await;
                    if patch && response.status() == StatusCode::OK {
                        mutations.fetch_add(1, Ordering::SeqCst);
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
    let id = AgentId("agt-delayed-settings".into());
    let (owner, old) = acquire(&store, &instances, &id).await;
    let peer = &instances[(owner + 1) % instances.len()];
    let claimant = &instances[owner].coordinator;
    claimant.handoff(&old, async { Ok(()) }).await.unwrap();
    let patch = client()
        .patch(format!("{}/api/v1/agents/{id}/settings", peer.address))
        .header("authorization", "Bearer synthetic-authorized")
        .header("idempotency-key", "one-settings-change")
        .header("content-type", "application/json")
        .body(r#"{"model":"synthetic"}"#)
        .send();
    tokio::pin!(patch);
    assert!(timeout(Duration::from_millis(150), &mut patch)
        .await
        .is_err());
    assert_eq!(invitations.load(Ordering::SeqCst), 1);
    assert_eq!(mutations.load(Ordering::SeqCst), 0);
    let current = claimant.acquire(&id).await.unwrap().unwrap();
    assert!(current.token.epoch > old.token.epoch);
    claimant.maintain().await.unwrap();
    peer.coordinator.maintain().await.unwrap();
    let response = patch.await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["instance"], current.token.instance_id);
    assert_eq!(body["epoch"], current.token.epoch);
    assert_eq!(body["idempotency"], "one-settings-change");
    assert_eq!(invitations.load(Ordering::SeqCst), 1);
    // One successful ingress and its single signed receiver.
    assert_eq!(mutations.load(Ordering::SeqCst), 2);

    claimant.handoff(&current, async { Ok(()) }).await.unwrap();
    let deadline = Instant::now() + Duration::from_millis(80);
    let target = peer.relay.ingress_destination(&id, Some(deadline)).await;
    assert!(matches!(target, Err(Refusal::OwnerMissing)));
    assert_eq!(invitations.load(Ordering::SeqCst), 2);
    assert_eq!(mutations.load(Ordering::SeqCst), 2);
}
