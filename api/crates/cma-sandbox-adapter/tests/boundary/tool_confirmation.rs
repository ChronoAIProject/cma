use cma_sandbox_adapter::tool_confirmation;
use cma_sandbox_adapter::tool_confirmation_policy::{
    tool_confirmation_delay_ms, tool_confirmation_retry,
};

#[test]
fn tool_confirmation_preserves_backoff_and_attempt_limit() {
    assert_eq!(tool_confirmation_delay_ms(0), None);
    assert_eq!(tool_confirmation_delay_ms(1), Some(50));
    assert_eq!(tool_confirmation_delay_ms(2), Some(100));
    assert_eq!(tool_confirmation_delay_ms(3), None);
    assert_eq!(tool_confirmation_delay_ms(usize::MAX), None);
    for attempt in 0..4 {
        assert_eq!(tool_confirmation_retry(attempt, true), attempt < 2);
        assert!(!tool_confirmation_retry(attempt, false));
    }
}

#[tokio::test(start_paused = true)]
async fn changed_authority_after_a_lost_reply_is_returned() {
    #[derive(Debug, PartialEq, Eq)]
    enum Error {
        Lost,
        Authority,
        Timeout,
    }
    let mut attempts = 0;
    let result = tool_confirmation::confirm(
        || {
            attempts += 1;
            std::future::ready(Err(if attempts == 1 {
                Error::Lost
            } else {
                Error::Authority
            }))
        },
        |error| *error == Error::Lost,
        || Error::Timeout,
    )
    .await;
    assert_eq!(result, Err(Error::Authority));
    assert_eq!(attempts, 2);
}
