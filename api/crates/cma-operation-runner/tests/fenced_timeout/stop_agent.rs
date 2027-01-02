use cma_operation_runner::fenced_timeout::{
    stop_agent::{execute_agent_stop, StopAgentPort},
    stop_agent_rules::{stop_reply, stop_wait_ms, StopDispatch, StopReply},
    Outcome,
};
use std::sync::Mutex;

#[test]
fn stop_reply_preserves_the_timed_provider_result() {
    assert!(stop_reply(StopDispatch::<u8, u8>::CustodyLost).is_none());
    assert!(matches!(
        stop_reply(StopDispatch::<u8, u8>::Reply(StopReply::Accepted(19))),
        Some(StopReply::Accepted(19))
    ));
}

#[test]
fn stop_deadline_equality_uses_renewed_custody() {
    assert_eq!(stop_wait_ms(true, 44_999, 45_000, 45_012), Some(1));
    assert_eq!(stop_wait_ms(true, 45_000, 45_000, 45_012), Some(12));
    assert_eq!(stop_wait_ms(false, 44_999, 45_000, 45_012), Some(13));
    assert_eq!(stop_wait_ms(true, 45_012, 45_000, 45_012), None);
    assert_eq!(
        stop_wait_ms(false, i64::MIN, 0, i64::MAX),
        Some(i64::MAX as u64)
    );
}

struct Recording {
    dispatch: Mutex<Option<StopDispatch<u8, u8>>>,
    custody: Result<u8, &'static str>,
    steps: Mutex<Vec<&'static str>>,
}

impl StopAgentPort for Recording {
    type Lease = u8;
    type Reply = u8;
    type Failure = u8;
    type Receipt = u8;
    type Error = &'static str;

    async fn dispatch(&self) -> StopDispatch<u8, u8> {
        self.steps.lock().unwrap().push("dispatch");
        self.dispatch.lock().unwrap().take().unwrap()
    }

    fn confirm_lease(&self) -> Result<u8, Self::Error> {
        self.steps.lock().unwrap().push("confirm");
        self.custody
    }

    fn validate_receipt(&self, reply: u8) -> Result<u8, Self::Error> {
        self.steps.lock().unwrap().push("validate");
        if reply != 19 {
            return Err("wrong receipt");
        }
        Ok(23)
    }

    async fn settle(&self, lease: u8, receipt: u8) -> Result<Outcome, Self::Error> {
        assert_eq!((lease, receipt), (17, 23));
        self.steps.lock().unwrap().push("settle");
        Ok(Outcome::Published)
    }

    async fn retry(&self, lease: u8, failure: u8) -> Result<Outcome, Self::Error> {
        assert_eq!((lease, failure), (17, 21));
        self.steps.lock().unwrap().push("retry");
        Ok(Outcome::RetryScheduled)
    }
}

#[tokio::test]
async fn stop_receipt_requires_fresh_custody_and_validation() {
    let checked = ["dispatch", "confirm"];
    let validated = ["dispatch", "confirm", "validate"];
    for (dispatch, custody, expected, steps) in [
        (
            StopDispatch::CustodyLost,
            Ok(17),
            Ok(Outcome::AwaitingQuiescence),
            &["dispatch"][..],
        ),
        (
            StopDispatch::Reply(StopReply::Accepted(19)),
            Ok(17),
            Ok(Outcome::Published),
            &["dispatch", "confirm", "validate", "settle"],
        ),
        (
            StopDispatch::Reply(StopReply::Accepted(18)),
            Ok(17),
            Err("wrong receipt"),
            &validated,
        ),
        (
            StopDispatch::Reply(StopReply::Accepted(19)),
            Err("lost"),
            Err("lost"),
            &checked,
        ),
        (
            StopDispatch::Reply(StopReply::StaleFence),
            Err("lost"),
            Err("lost"),
            &checked,
        ),
        (
            StopDispatch::Reply(StopReply::StaleFence),
            Ok(17),
            Ok(Outcome::StaleFence),
            &checked,
        ),
        (
            StopDispatch::Reply(StopReply::AccessRevoked),
            Ok(17),
            Ok(Outcome::Superseded),
            &checked,
        ),
        (
            StopDispatch::Reply(StopReply::TimedOut),
            Ok(17),
            Ok(Outcome::AwaitingQuiescence),
            &checked,
        ),
        (
            StopDispatch::Reply(StopReply::Failed(21)),
            Ok(17),
            Ok(Outcome::RetryScheduled),
            &["dispatch", "confirm", "retry"],
        ),
    ] {
        let port = Recording {
            dispatch: Mutex::new(Some(dispatch)),
            custody,
            steps: Mutex::new(Vec::new()),
        };
        assert_eq!(execute_agent_stop(&port).await, expected);
        assert_eq!(port.steps.into_inner().unwrap(), steps);
    }
}
