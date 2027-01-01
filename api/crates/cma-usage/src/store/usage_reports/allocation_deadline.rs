//! Allocation cursors have a finite wall budget in addition to Mongo maxTimeMS.
use super::{unavailable, Result};
use crate::allocation_deadline_rule::allocation_deadline_outcome;
use std::{future::Future, time::Duration};

pub const ALLOCATION_DB_DEADLINE: Duration = Duration::from_secs(5);
const ALLOCATION_OPERATION_DEADLINE: Duration = Duration::from_secs(10);
// Pool-wide hold protection allows one bounded allocation operation plus slack.
// Checkout, connection establishment, and other Mongo operations retain 2 s.
pub const REPORTING_HOLD_DEADLINE: Duration = Duration::from_secs(6);

// formal: blocked — Bound one allocation operation by its deadline and keep its own result. | Tokio timer | allocation_deadline_outcome selects the answer from the finished or elapsed operation. | store::usage_reports::allocation_deadline::tests::allocation_interval_stage_deadline_drops_incomplete_work
pub async fn allocation_operation<T>(operation: impl Future<Output = Result<T>>) -> Result<T> {
    let result = tokio::time::timeout(ALLOCATION_OPERATION_DEADLINE, operation).await;
    let outcome = allocation_deadline_outcome(result.ok());
    if outcome.trace_timeout {
        unavailable("allocation operation deadline exceeded");
    }
    outcome.result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{pool::configure_pool, sandbox_metrics::MetricsError};
    use mongodb::options::ClientOptions;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };

    #[tokio::test(start_paused = true)]
    async fn allocation_interval_stage_deadline_drops_incomplete_work() {
        struct DropMark(Arc<AtomicBool>);
        impl Drop for DropMark {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
        let dropped = Arc::new(AtomicBool::new(false));
        let began = tokio::time::Instant::now();
        let result: Result<()> = allocation_operation(async {
            let _mark = DropMark(dropped.clone());
            std::future::pending().await
        })
        .await;
        assert!(matches!(result, Err(MetricsError::Unavailable)));
        assert!(dropped.load(Ordering::SeqCst));
        assert_eq!(began.elapsed(), ALLOCATION_OPERATION_DEADLINE);
    }

    #[tokio::test(start_paused = true)]
    async fn allocation_interval_stage_accepts_bounded_work_and_preserves_errors() {
        assert_eq!(
            allocation_operation(async {
                tokio::time::sleep(ALLOCATION_DB_DEADLINE).await;
                Ok(17)
            })
            .await
            .unwrap(),
            17
        );
        assert!(matches!(
            allocation_operation(async { Err::<(), _>(MetricsError::Forbidden) }).await,
            Err(MetricsError::Forbidden)
        ));
        let mut options = ClientOptions::default();
        configure_pool(&mut options, 4);
        assert_eq!(options.connect_timeout, Some(Duration::from_secs(2)));
        assert_eq!(
            options.server_selection_timeout,
            Some(Duration::from_secs(2))
        );
    }
}
