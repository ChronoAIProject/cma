use cma_sandbox_ops::reconciliation_startup_batch::run;
use std::cell::Cell;
use tokio::sync::oneshot;

#[tokio::test]
async fn retains_the_first_error_and_reports_the_contiguous_success_prefix() {
    let started = Cell::new(0);
    let (senders, receivers): (Vec<_>, Vec<_>) = (0..6)
        .map(|_| oneshot::channel::<Result<bool, &str>>())
        .unzip();
    let mut senders: Vec<_> = senders.into_iter().map(Some).collect();
    let batch = run(
        receivers,
        5,
        || false,
        |receiver| async {
            started.set(started.get() + 1);
            receiver.await.unwrap()
        },
    );
    tokio::pin!(batch);
    assert!(futures_util::poll!(&mut batch).is_pending());
    assert_eq!(started.get(), 5);
    for (index, outcome) in [
        (4, Err("observed first")),
        (1, Ok(true)),
        (3, Err("observed later")),
        (0, Ok(true)),
        (2, Ok(false)),
    ] {
        senders[index].take().unwrap().send(outcome).unwrap();
        if index != 2 {
            assert!(futures_util::poll!(&mut batch).is_pending());
            assert_eq!(started.get(), 5);
        }
    }
    let report = batch.await;
    assert_eq!((report.started, report.settled, report.deferred), (5, 5, 1));
    assert_eq!(report.peak, 5);
    assert_eq!(report.settled_prefix, 2);
    assert_eq!(report.error, Some("observed first"));
}

#[tokio::test]
#[should_panic(expected = "startup binding concurrency limit must be positive")]
async fn zero_limit_refuses_before_starting_any_work() {
    let _ = run(
        [0],
        0,
        || false,
        |_| async {
            panic!("an operation started with no capacity");
            #[allow(unreachable_code)]
            Ok::<_, ()>(true)
        },
    )
    .await;
}
