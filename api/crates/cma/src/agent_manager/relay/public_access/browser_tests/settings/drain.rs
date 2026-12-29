use super::*;
use futures_util::FutureExt;
use tokio::sync::Notify;

#[tokio::test]
async fn first_model_patch_crosses_a_draining_owner_only_after_exact_handoff() {
    draining_patch(Release::Target).await;
}

#[tokio::test]
async fn releasing_another_agent_does_not_authorize_the_model_patch() {
    draining_patch(Release::Other).await;
}

#[tokio::test]
async fn a_draining_owner_that_keeps_its_lease_refuses_the_model_patch() {
    draining_patch(Release::Neither).await;
}

#[tokio::test]
async fn withdrawing_the_ingress_during_handoff_refuses_the_model_patch() {
    draining_patch(Release::IngressStops).await;
}

enum Release {
    Target,
    Other,
    Neither,
    IngressStops,
}

async fn draining_patch(release: Release) {
    let observed = Arc::new(Notify::new());
    let store = Arc::new(CountedStore {
        owner_read: Some(observed.clone()),
        ..Default::default()
    });
    let browser = Browser::new(crate::auth::http_projection::PROJECTION, true).await;
    let (old_app, old, old_entries) = settings_relay(
        store.clone(),
        &browser,
        "old",
        "http://127.0.0.1:1".into(),
        false,
    )
    .await;
    let id = AgentId("agt-public".into());
    let held = old.acquire(&id).await.unwrap().unwrap();
    let other = old
        .acquire(&AgentId("another-agent".into()))
        .await
        .unwrap()
        .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let receiver_browser = Browser::new(crate::auth::http_projection::PROJECTION, true).await;
    let (receiver, owner, owner_entries) = settings_relay(
        store.clone(),
        &receiver_browser,
        "owner",
        format!("http://{}", listener.local_addr().unwrap()),
        false,
    )
    .await;
    let (ingress, entry, entry_entries) = settings_relay(
        store.clone(),
        &browser,
        "ingress",
        "http://127.0.0.1:1".into(),
        false,
    )
    .await;
    old.begin_drain().await;
    assert!(owner.is_ready() && entry.is_ready());
    assert_eq!(
        store.inner.owner(&id).await.unwrap().unwrap().token,
        held.token
    );
    let server = tokio::spawn(async move { axum::serve(listener, receiver).await.unwrap() });

    // Discard setup observations. Poll the original request through its first
    // lookup before completing the handoff, even on the refusing implementation.
    let _ = observed.notified().now_or_never();
    let before = browser.provider_calls();
    let before_owner = receiver_browser.provider_calls();
    let patch = ingress.oneshot(settings_request(&browser));
    tokio::pin!(patch);
    let early = tokio::select! {
        biased;
        response = &mut patch => Some(response.unwrap()),
        () = observed.notified() => None,
    };
    match release {
        Release::Target => {
            old.handoff(&held, async { Ok(()) }).await.unwrap();
            owner.acquire(&id).await.unwrap().unwrap();
        }
        Release::Other => old.handoff(&other, async { Ok(()) }).await.unwrap(),
        Release::Neither => {}
        Release::IngressStops => entry.stop_admission(),
    }
    if entry.is_ready() {
        entry.maintain_legacy_confirmed().await.unwrap().unwrap();
    }
    let response = match early {
        Some(response) => response,
        None => tokio::time::timeout(std::time::Duration::from_secs(4), patch)
            .await
            .unwrap()
            .unwrap(),
    };
    let current = store.inner.owner(&id).await.unwrap().unwrap().token;
    assert_eq!(browser.provider_calls(), (before.0 + 1, before.1 + 1));
    assert!(entry_entries.lock().unwrap().is_empty());
    assert!(old_entries.lock().unwrap().is_empty());
    if matches!(release, Release::Target) {
        assert_eq!(response.status(), StatusCode::OK);
        assert!(current.epoch > held.token.epoch);
        assert_eq!(current.instance_id, owner.instance_id);
        assert_eq!(owner_entries.lock().unwrap().as_slice(), &[current]);
        assert_eq!(
            receiver_browser.provider_calls(),
            (before_owner.0 + 1, before_owner.1 + 1)
        );
    } else {
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(current, held.token);
        assert!(owner_entries.lock().unwrap().is_empty());
        assert_eq!(receiver_browser.provider_calls(), before_owner);
    }
    drop(old_app);
    server.abort();
}
