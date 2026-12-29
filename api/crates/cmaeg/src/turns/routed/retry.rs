//! Provider start retries retain pacing with the frozen request.
use super::{
    start_decision::{retry_delay_ms, retry_record, RetryRecord},
    ExecutionError, Journal, Lease, Phase,
};
use std::time::Duration;

const DEFAULT_RETRY: Duration = Duration::from_secs(5);

impl Journal {
    pub(super) async fn refuse_exhausted_retry(
        &self,
        lease: &mut Lease,
    ) -> Result<bool, ExecutionError> {
        if lease.state.phase == Phase::Prepared
            && lease
                .state
                .busy_retry_deadline_ms
                .is_some_and(|deadline| (self.clock_ms)() > deadline)
        {
            self.transition(
                lease,
                Phase::Refused {
                    code: "busy_retry_exhausted".into(),
                },
            )
            .await?;
            return Ok(true);
        }
        Ok(false)
    }

    // formal: core — Convert the journal's eligible retry phase and time to a scheduler delay. | start_decision::retry_delay_ms
    pub(super) fn retry_delay(&self, lease: &Lease) -> Option<Duration> {
        retry_delay_ms(
            matches!(lease.state.phase, Phase::Prepared | Phase::Unknown),
            lease.state.retry_not_before_ms,
            (self.clock_ms)(),
        )
        .map(Duration::from_millis)
    }

    // formal: core — Convert the retry times and persist the planned custody under the current lease. | start_decision::retry_record
    pub(super) async fn defer_retry(
        &self,
        lease: &mut Lease,
        retry_after: Option<Duration>,
        retain_uncertainty: bool,
    ) -> Result<Option<Duration>, ExecutionError> {
        self.guard(lease).await?;
        if lease.state.phase != Phase::Starting {
            return Err(ExecutionError::Invalid);
        }
        let delay = retry_after.unwrap_or(DEFAULT_RETRY);
        let now = (self.clock_ms)();
        let mut next = lease.state.clone();
        let retry_at = i64::try_from(delay.as_millis())
            .ok()
            .and_then(|millis| now.checked_add(millis));
        let deadline = next.busy_retry_deadline_ms.unwrap_or_else(|| {
            now.saturating_add(
                self.busy_retry_max
                    .as_millis()
                    .try_into()
                    .unwrap_or(i64::MAX),
            )
        });
        let scheduled = match retry_record(retry_at, deadline, retain_uncertainty) {
            RetryRecord::Unconfirmed(at) => {
                // The original turn deadline still bounds this start.
                next.phase = Phase::Unknown;
                next.retry_not_before_ms = Some(at);
                Some(delay)
            }
            RetryRecord::Prepared(at) => {
                next.phase = Phase::Prepared;
                next.retry_not_before_ms = Some(at);
                next.busy_retry_deadline_ms = Some(deadline);
                Some(delay)
            }
            RetryRecord::Exhausted => {
                next.phase = Phase::Refused {
                    code: "busy_retry_exhausted".into(),
                };
                next.retry_not_before_ms = None;
                next.busy_retry_deadline_ms = Some(deadline);
                None
            }
        };
        self.commit(lease, next).await?;
        Ok(scheduled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::turns::routed::{
        test_support::{supported, Setup},
        DispatchOutcome, Dispatcher, StartResult,
    };
    use std::sync::atomic::Ordering;

    #[tokio::test]
    async fn restarted_dispatcher_respects_retained_retry_deadline_and_frozen_request() {
        let setup = Setup::new(supported()).await;
        *setup.port.next.lock().unwrap() = Some(StartResult::NotAcceptedWithCode {
            code: "conversation_not_ready".into(),
            retry_after: Some(Duration::from_secs(30)),
        });
        assert!(matches!(
            setup.dispatch().await.unwrap(),
            DispatchOutcome::Retry(delay) if delay == Duration::from_secs(30)
        ));
        let dispatcher = Dispatcher::new(
            setup.server.store(),
            setup.journal().clone(),
            setup.current.clone(),
            setup.port.clone(),
        );
        let retry = dispatcher
            .dispatch(&setup.plan.identity, &setup.target().id, "restarted")
            .await
            .unwrap();
        assert!(matches!(retry, DispatchOutcome::Retry(delay) if delay == Duration::from_secs(30)));
        assert_eq!(setup.port.starts.lock().unwrap().len(), 1);
        setup.server.memory.clock.fetch_add(29, Ordering::SeqCst);
        assert!(matches!(
            dispatcher.dispatch(&setup.plan.identity, &setup.target().id, "restarted").await.unwrap(),
            DispatchOutcome::Retry(delay) if delay == Duration::from_secs(1)
        ));
        assert_eq!(setup.port.starts.lock().unwrap().len(), 1);
        setup.server.memory.clock.fetch_add(1, Ordering::SeqCst);
        assert!(matches!(
            dispatcher
                .dispatch(&setup.plan.identity, &setup.target().id, "restarted")
                .await
                .unwrap(),
            DispatchOutcome::Replay { .. }
        ));
        let starts = setup.port.starts.lock().unwrap();
        assert_eq!(starts.len(), 2);
        assert_eq!(starts[0].0, starts[1].0);
        assert_eq!(setup.port.prepares.load(Ordering::SeqCst), 1);
    }
}
