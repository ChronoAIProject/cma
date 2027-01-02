//! A check that finds no free place asks again shortly, not in the next round.
use super::longest_message::lost;
use super::*;
use crate::background::{shared, BackgroundWork};
use std::time::Duration;

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn stale_turn_refused_round_runs_when_a_place_is_free() {
    let (case, check, id) = lost("lost message").await;
    check.let_the_runtime_answer();
    let other = BackgroundWork::new(
        shared(),
        "other_work",
        Duration::from_secs(1),
        Duration::from_secs(1),
    );
    let places = [
        other.acquire_startup_permit().await,
        other.acquire_startup_permit().await,
    ];
    let running = check.start();
    // The first round and the hint of the lost send both find no place.
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(running.calls(), (0, 0));
    assert!(case.agent().await.conversation.active_turn.is_some());

    drop(places);
    let waited = case.until_closed().await;
    println!("closed {waited:?} after a place was free");
    assert!(waited < Duration::from_secs(5), "closed after {waited:?}");
    assert_eq!(running.calls(), (1, 0));
    case.assert_not_received(&id).await;
    running.stop().await;
    case.finish().await;
}
