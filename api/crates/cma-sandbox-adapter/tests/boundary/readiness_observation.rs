use cma_sandbox_adapter::readiness_observation::NativeReadinessObservation;
use std::future::{pending, poll_fn, Future};

#[tokio::test]
async fn readiness_timeout_uses_only_the_latest_validated_pending_observation() {
    let observation = NativeReadinessObservation::default();
    let reason = || observation.timeout("pending", "timed out");

    assert_eq!(reason(), "timed out");
    assert_eq!(
        observation.observe(async { Ok::<_, u8>(None::<u8>) }).await,
        Ok(None)
    );
    assert_eq!(reason(), "pending");
    {
        let next = observation.observe(pending::<Result<Option<u8>, u8>>());
        tokio::pin!(next);
        poll_fn(|ctx| {
            assert!(next.as_mut().poll(ctx).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        assert_eq!(reason(), "timed out");
    }

    observation.set_pending(true);
    assert_eq!(
        observation
            .observe(async { Err::<Option<u8>, _>(3u8) })
            .await,
        Err(3)
    );
    assert_eq!(reason(), "timed out");
    observation.set_pending(true);
    assert_eq!(
        observation.observe(async { Ok::<_, u8>(Some(0u8)) }).await,
        Ok(Some(0))
    );
    assert_eq!(reason(), "timed out");
}
