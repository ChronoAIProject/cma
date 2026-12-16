use super::*;
use futures_util::{FutureExt, Stream};
use std::{
    pin::Pin,
    task::{Context, Wake, Waker},
};

#[derive(Default)]
struct RefreshWake(AtomicBool);

impl Wake for RefreshWake {
    fn wake(self: Arc<Self>) {
        self.0.store(true, Ordering::Relaxed);
    }
}

#[tokio::test]
async fn simultaneous_activity_streams_spread_idle_rechecks_within_one_second() {
    let (_server, mut state, request, mut creator) = fixture_app().await;
    let _auth = live_auth(&mut state, &mut creator).await;
    let mut streams = Vec::new();
    for _ in 0..100 {
        let response = crate::http::activity::stream(
            State(state.clone()),
            creator.clone(),
            Path(request.channel.id.to_string()),
            Query(Default::default()),
            auth_headers(),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        streams.push(response.into_body().into_data_stream());
    }

    tokio::time::pause();
    let mut wakes = Vec::new();
    for stream in &mut streams {
        let first = stream.next().now_or_never().unwrap().unwrap().unwrap();
        assert!(std::str::from_utf8(&first)
            .unwrap()
            .contains("event: activity"));
        let wake = Arc::new(RefreshWake::default());
        let waker = Waker::from(wake.clone());
        assert!(Pin::new(stream)
            .poll_next(&mut Context::from_waker(&waker))
            .is_pending());
        wakes.push(wake);
    }

    // No Activity or broadcast was published. Only the polling timers can
    // wake the bodies before the 15-second transport heartbeat.
    // Tokio rounds timer registrations up to its next millisecond tick.
    tokio::time::advance(Duration::from_millis(1)).await;
    let mut woken = 0;
    for _ in 0..10 {
        tokio::time::advance(Duration::from_millis(100)).await;
        tokio::task::yield_now().await;
        let total = wakes
            .iter()
            .filter(|wake| wake.0.load(Ordering::Relaxed))
            .count();
        assert!(total - woken <= 60, "idle rechecks woke together");
        woken = total;
    }
    assert_eq!(woken, 100, "idle recheck exceeded the one-second bound");
}
