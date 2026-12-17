//! Best-effort provider start order within one conversation.
use super::{fake_provider::FakeProviderConfig, media_ingress::photo, support::Fixture};
use cmaeg::{
    ingress::launch::{LaunchOutcome, TurnLauncher},
    TurnConfig,
};
use std::time::Duration;

/// Media turns' provider starts take `delay`; text turns start at once.
async fn fixture(delay: Duration) -> Fixture {
    let config = FakeProviderConfig {
        attachment_delay: delay,
        ..Default::default()
    };
    Fixture::new(config, TurnConfig::default(), 8).await
}

/// The provider turn requests, oldest first, as (input contains media, time).
fn arrivals(fixture: &Fixture) -> Vec<(bool, std::time::Instant)> {
    fixture
        .fake
        .requests()
        .into_iter()
        .filter(|request| request.method == "POST")
        .map(|request| (request.body.contains("[Attachments:"), request.received_at))
        .collect()
}

#[tokio::test]
async fn different_conversations_are_not_ordered() {
    let mut fixture = fixture(Duration::from_secs(1)).await;
    let media = fixture.request_with_kind("unordered-media", Some(photo()));
    let text = fixture.request("unordered-text");
    assert_ne!(media.conversation_id, text.conversation_id);
    let runner = fixture.runner.clone();
    let first = tokio::spawn(async move { runner.launch(media).await });
    tokio::time::sleep(Duration::from_millis(10)).await;
    let outcome = fixture.runner.launch(text).await;
    assert!(matches!(outcome, LaunchOutcome::Admitted { .. }));
    fixture.wait_for_posts(2).await;
    assert!(matches!(
        first.await.unwrap(),
        LaunchOutcome::Admitted { .. }
    ));
    let arrivals = arrivals(&fixture);
    assert!(arrivals[1].1 - arrivals[0].1 < Duration::from_millis(500));
    fixture.terminal().await.assert_completed();
    fixture.fake.close().await;
}

struct HeldAuthority {
    inner: std::sync::Arc<dyn cmaeg::turns::routed::Authority>,
    first: std::sync::atomic::AtomicBool,
    media_entered: tokio::sync::Notify,
    text_entered: tokio::sync::Notify,
    release: tokio::sync::Notify,
}
impl cmaeg::turns::routed::Authority for HeldAuthority {
    fn current<'a>(
        &'a self,
        identity: &'a cmaeg::ingress::routing_store::EventIdentity,
    ) -> futures_util::future::BoxFuture<
        'a,
        Result<
            std::sync::Arc<cmaeg::channels::resolver::ResolvedChannel>,
            cmaeg::turns::routed::ExecutionError,
        >,
    > {
        Box::pin(async move {
            if identity.event_id.as_str() == "ordered-media"
                && self.first.swap(false, std::sync::atomic::Ordering::SeqCst)
            {
                self.media_entered.notify_one();
                self.release.notified().await;
            }
            if identity.event_id.as_str() == "ordered-text" {
                self.text_entered.notify_one();
            }
            self.inner.current(identity).await
        })
    }
}

#[tokio::test]
async fn admitted_media_with_stalled_authority_posts_before_later_text() {
    verify_admission_order(false).await;
}

#[tokio::test]
async fn duplicate_media_admission_cannot_strand_or_bypass_its_ordering_ticket() {
    verify_admission_order(true).await;
}

async fn verify_admission_order(duplicate: bool) {
    use std::sync::{atomic::AtomicBool, Arc};
    let mut fixture = fixture(Duration::ZERO).await;
    let authority = Arc::new(HeldAuthority {
        inner: fixture.routed_deps.authority.clone(),
        first: AtomicBool::new(true),
        media_entered: Default::default(),
        text_entered: Default::default(),
        release: Default::default(),
    });
    fixture.routed_deps.authority = authority.clone();
    fixture.runner = Arc::new(crate::routed_harness::compose_test_routed(
        fixture.routed_deps.clone(),
        Default::default(),
    ));
    let media = fixture.request_with_kind("ordered-media", Some(photo()));
    let mut text = fixture.request("ordered-text");
    text.conversation_id = media.conversation_id.clone();
    let mut event = text
        .event_ref
        .open(
            &fixture.keys,
            time::OffsetDateTime::now_utc().unix_timestamp(),
        )
        .unwrap()
        .payload;
    event.conversation_id = media.conversation_id.clone();
    text.event_ref = cmaeg_core::seal::EventRef::seal(&event, &fixture.keys).unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        assert!(matches!(
            fixture.runner.launch(media.clone()).await,
            LaunchOutcome::Admitted { .. }
        ));
        authority.media_entered.notified().await;
        if duplicate {
            assert!(matches!(
                fixture.runner.launch(media).await,
                LaunchOutcome::Admitted { .. }
            ));
        }
        assert!(matches!(
            fixture.runner.launch(text).await,
            LaunchOutcome::Admitted { .. }
        ));
        authority.text_entered.notified().await;
        while !fixture
            .fake
            .requests()
            .iter()
            .any(|request| request.method == "PUT")
        {
            tokio::task::yield_now().await;
        }
        authority.release.notify_one();
        fixture.wait_for_posts(2).await;
    })
    .await
    .expect("ordered dispatch must make progress");
    let events: Vec<String> = fixture
        .fake
        .requests()
        .iter()
        .filter(|request| request.method == "POST")
        .map(|request| {
            serde_json::from_str::<serde_json::Value>(&request.body).unwrap()["metadata"]
                ["cmaeg.event"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    assert_eq!(events, ["ordered-media", "ordered-text"]);
    fixture.terminal().await.assert_completed();
}
