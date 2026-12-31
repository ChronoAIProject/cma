use cma_sandbox_ops::sandbox::reconciliation_platform::{
    PlatformSpendSchedule, PlatformSpendSweep,
};
use layer2_core::budget::BudgetError;
use std::{
    collections::VecDeque,
    sync::Mutex,
    time::{Duration, SystemTime},
};

struct RecordedSpend {
    outcomes: Mutex<VecDeque<Result<Option<bool>, BudgetError>>>,
    evaluated_at: Mutex<Vec<u64>>,
}

#[async_trait::async_trait]
impl PlatformSpendSweep for RecordedSpend {
    async fn evaluate_platform_spend(&self, now: u64) -> Result<Option<bool>, BudgetError> {
        self.evaluated_at.lock().unwrap().push(now);
        self.outcomes.lock().unwrap().pop_front().unwrap()
    }
}

#[tokio::test]
async fn records_exact_calls_and_retries_a_failed_evaluation() {
    let schedule = PlatformSpendSchedule::default();
    let port = RecordedSpend {
        outcomes: Mutex::new(VecDeque::from([
            Ok(Some(true)),
            Err(BudgetError::Unavailable),
            Ok(Some(false)),
            Ok(Some(true)),
            Ok(None),
        ])),
        evaluated_at: Mutex::new(Vec::new()),
    };
    let at = SystemTime::UNIX_EPOCH + Duration::from_secs(100);
    assert!(schedule.stop(Some(&port), at).await);
    assert!(!schedule.stop(None, at).await);
    assert!(
        schedule
            .stop(Some(&port), at + Duration::from_nanos(14_999_999_999))
            .await
    );
    assert_eq!(*port.evaluated_at.lock().unwrap(), [100]);

    let boundary = at + Duration::from_secs(15);
    assert!(schedule.stop(Some(&port), boundary).await);
    assert!(!schedule.stop(Some(&port), boundary).await);
    assert_eq!(*port.evaluated_at.lock().unwrap(), [100, 115, 115]);

    let rolled_back = boundary - Duration::from_secs(1);
    assert!(schedule.stop(Some(&port), rolled_back).await);
    let before_epoch = SystemTime::UNIX_EPOCH - Duration::from_secs(1);
    assert!(!schedule.stop(Some(&port), before_epoch).await);
    assert!(!schedule.stop(Some(&port), before_epoch).await);
    assert_eq!(*port.evaluated_at.lock().unwrap(), [100, 115, 115, 114, 0]);
}
