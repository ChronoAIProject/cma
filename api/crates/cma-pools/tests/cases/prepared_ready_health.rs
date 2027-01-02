#[test]
fn prepared_health_uses_the_first_runner_and_exact_claim() {
    use cma_pools::prepared_ready_health::{
        install_prepared_ready_health, request_prepared_ready_health, ReadyHealthResult,
        READY_HEALTH_LEASE,
    };
    use std::future::{ready, Future, Ready};
    use std::sync::OnceLock;
    use std::task::{Context, Poll, Waker};

    let slot = OnceLock::new();
    assert_eq!(READY_HEALTH_LEASE.as_secs(), 60);
    let context = &mut Context::from_waker(Waker::noop());
    let unconfigured = std::pin::pin!(request_prepared_ready_health(
        slot.get(),
        || -> Ready<Result<Option<u64>, u64>> { panic!("claim without a runner") },
        |_: &&str, _| ready(Ok::<(), u64>(())),
    ));
    assert!(matches!(
        unconfigured.poll(context),
        Poll::Ready(ReadyHealthResult::Quiet)
    ));

    assert!(install_prepared_ready_health(&slot, "first"));
    assert!(!install_prepared_ready_health(&slot, "second"));
    let mut publications = 0;
    {
        let claimed = std::pin::pin!(request_prepared_ready_health(
            slot.get(),
            || ready(Ok::<_, u64>(Some(7u64))),
            |runner, claim| {
                publications += 1;
                assert_eq!((*runner, claim), ("first", 7));
                ready(Err(37u64))
            },
        ));
        assert!(matches!(
            claimed.poll(context),
            Poll::Ready(ReadyHealthResult::PublicationFailed(37))
        ));
    }
    assert_eq!(publications, 1);

    let absent = std::pin::pin!(request_prepared_ready_health(
        slot.get(),
        || ready(Ok::<Option<u64>, u64>(None)),
        |_, _| -> Ready<Result<(), u64>> { panic!("publish without a claim") },
    ));
    assert!(matches!(
        absent.poll(context),
        Poll::Ready(ReadyHealthResult::Quiet)
    ));

    let failed = std::pin::pin!(request_prepared_ready_health(
        slot.get(),
        || ready(Err::<Option<u64>, _>(47)),
        |_, _| -> Ready<Result<(), u64>> { panic!("publish after claim failure") },
    ));
    assert!(matches!(
        failed.poll(context),
        Poll::Ready(ReadyHealthResult::ClaimFailed(47))
    ));

    let published = std::pin::pin!(request_prepared_ready_health(
        slot.get(),
        || ready(Ok::<_, u64>(Some(19))),
        |runner, claim| {
            assert_eq!((*runner, claim), ("first", 19));
            ready(Ok::<(), u64>(()))
        },
    ));
    assert!(matches!(
        published.poll(context),
        Poll::Ready(ReadyHealthResult::Quiet)
    ));
}
