use std::cell::{Cell, RefCell};
use std::future::{poll_fn, Future};
use std::task::{Context, Poll, Waker};

use cma_operation_runner::fenced_timeout::control_retry::publish_control_retry;
use cma_operation_runner::fenced_timeout::{Confirmed, Outcome};

#[derive(Debug, PartialEq, Eq)]
enum Effect {
    ReadTail,
    WriteRetry(Option<u64>),
}

#[test]
fn retry_write_waits_for_the_exact_history_tail() {
    let events = RefCell::new(Vec::new());
    let read_ready = Cell::new(false);
    let write_ready = Cell::new(false);
    let read = async {
        events.borrow_mut().push(Effect::ReadTail);
        poll_fn(|_| {
            if read_ready.get() {
                Poll::Ready(Ok::<_, &'static str>(Some(27)))
            } else {
                Poll::Pending
            }
        })
        .await
    };
    let mut retry = std::pin::pin!(publish_control_retry(read, async |tail| {
        events.borrow_mut().push(Effect::WriteRetry(tail));
        poll_fn(|_| {
            if write_ready.get() {
                Poll::Ready(Ok(Confirmed::Applied(())))
            } else {
                Poll::Pending
            }
        })
        .await
    }));
    let mut context = Context::from_waker(Waker::noop());
    assert!(retry.as_mut().poll(&mut context).is_pending());
    assert_eq!(*events.borrow(), [Effect::ReadTail]);

    read_ready.set(true);
    assert!(retry.as_mut().poll(&mut context).is_pending());
    assert_eq!(
        *events.borrow(),
        [Effect::ReadTail, Effect::WriteRetry(Some(27))]
    );

    write_ready.set(true);
    assert_eq!(
        retry.as_mut().poll(&mut context),
        Poll::Ready(Ok(Outcome::RetryScheduled))
    );
    assert_eq!(
        *events.borrow(),
        [Effect::ReadTail, Effect::WriteRetry(Some(27))]
    );
}

#[tokio::test]
async fn retry_keeps_the_read_error_and_guarded_disposition() {
    let read_failure = publish_control_retry(async { Err::<Option<u64>, _>("read") }, async |_| {
        panic!("write after unsuccessful history read")
    })
    .await;
    assert_eq!(read_failure, Err("read"));

    for (reported, expected) in [
        (Ok(Confirmed::Replayed(())), Ok(Outcome::RetryScheduled)),
        (Ok(Confirmed::StaleFence), Ok(Outcome::StaleFence)),
        (Ok(Confirmed::Superseded), Ok(Outcome::Superseded)),
        (Err("write"), Err("write")),
    ] {
        let result = publish_control_retry(async { Ok(None::<u64>) }, async |tail| {
            assert_eq!(tail, None);
            reported
        })
        .await;
        assert_eq!(result, expected);
    }
}
