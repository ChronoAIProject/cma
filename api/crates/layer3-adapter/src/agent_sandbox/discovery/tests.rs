use super::*;
use std::cell::Cell;
use tokio::time::Instant;

#[tokio::test(start_paused = true)]
async fn an_api_that_never_answers_ends_the_check_after_every_attempt() {
    let calls = Cell::new(0);
    let started = Instant::now();
    let result: Result<()> = read("version", || {
        calls.set(calls.get() + 1);
        std::future::pending()
    })
    .await;
    assert!(result.is_err());
    assert_eq!(calls.get(), ATTEMPTS);
    assert_eq!(started.elapsed(), ATTEMPT_LIMIT * ATTEMPTS);
}

#[tokio::test(start_paused = true)]
async fn an_api_error_is_an_answer_and_is_never_repeated() {
    let calls = Cell::new(0);
    let started = Instant::now();
    let result: Result<()> = read("version", || {
        calls.set(calls.get() + 1);
        async { Err(kube::Error::LinesCodecMaxLineLengthExceeded) }
    })
    .await;
    assert!(result.is_err());
    assert_eq!(calls.get(), 1);
    assert_eq!(started.elapsed(), Duration::ZERO);
}
