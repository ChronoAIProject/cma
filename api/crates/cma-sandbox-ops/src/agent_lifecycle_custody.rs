//! Discover and reclaim lost Agent lifecycle custody in the current routing view.

use crate::lifecycle_authority_rules::lifecycle_takeover_eligible;
use crate::lifecycle_takeover::scan_with_retry;
use layer2_core::StoreError;
use std::sync::Arc;

/// The assigned buckets and rank from one confirmed placement snapshot.
pub trait LifecyclePlacement: Send + Sync {
    fn assigned_buckets(&self) -> &[u16];
    fn is_rank_zero(&self) -> bool;
}

/// The placement and live holders observed together by the routing adapter.
pub struct LifecycleScope {
    pub placement: Arc<dyn LifecyclePlacement>,
    pub live_members: Vec<String>,
}

pub trait LifecycleTakeoverClaim: Send + Sync {
    /// Return the shard and original holder from the claim used for settlement.
    fn shard_and_holder(&self) -> (Option<u16>, &str);
}

#[async_trait::async_trait]
pub trait LifecycleCustodyStore: Send + Sync {
    type Claim: LifecycleTakeoverClaim;
    type Record: Send;

    async fn discover_lost_claims(
        &self,
        live_members: Vec<String>,
        buckets: &[u16],
        include_unsharded: bool,
    ) -> Result<Vec<Self::Claim>, StoreError>;

    async fn take_over_verified_lifecycle(
        &self,
        claim: &Self::Claim,
        successor: &str,
    ) -> Result<Option<Self::Record>, StoreError>;
}

// formal: blocked — The routing observation and async store read run under scan_with_retry and its lifecycle_takeover_retry rule. An absent placement supplies no discovery authority. | lifecycle_custody::takeover_uses_current_placement_and_original_claim
pub async fn lost_lifecycle_claims<S: LifecycleCustodyStore>(
    store: &S,
    current_scope: impl Fn() -> Option<LifecycleScope> + Sync,
) -> Result<Vec<S::Claim>, StoreError> {
    scan_with_retry(|| async {
        let Some(scope) = current_scope() else {
            return Ok(Vec::new());
        };
        store
            .discover_lost_claims(
                scope.live_members,
                scope.placement.assigned_buckets(),
                scope.placement.is_rank_zero(),
            )
            .await
    })
    .await
}

// formal: blocked — The routing port supplies the current placement. lifecycle_takeover_eligible qualifies that view and the original store claim before the async guarded takeover. | lifecycle_custody::takeover_uses_current_placement_and_original_claim
pub async fn take_over_lifecycle<S: LifecycleCustodyStore>(
    store: &S,
    scope: Option<LifecycleScope>,
    claim: &S::Claim,
    successor: &str,
) -> Result<Option<S::Record>, StoreError> {
    let Some(scope) = scope else {
        return Ok(None);
    };
    let (shard, holder) = claim.shard_and_holder();
    if !lifecycle_takeover_eligible(
        shard,
        scope.placement.assigned_buckets(),
        scope.placement.is_rank_zero(),
        holder,
        &scope.live_members,
    ) {
        return Ok(None);
    }
    store.take_over_verified_lifecycle(claim, successor).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        future::{pending, ready},
        time::Duration,
    };
    use tokio::time::Instant;

    #[tokio::test(start_paused = true)]
    async fn retries_a_failed_takeover_scan_without_another_wake() {
        let start = Instant::now();
        let mut attempts = 0;
        let claims = scan_with_retry(|| {
            attempts += 1;
            ready(if attempts == 1 {
                Err(StoreError::Unavailable("fixture network error".into()))
            } else {
                Ok(vec!["original-operation"])
            })
        })
        .await
        .unwrap();

        assert_eq!(claims, ["original-operation"]);
        assert_eq!(attempts, 2);
        assert_eq!(start.elapsed(), Duration::from_millis(100));
    }

    #[tokio::test(start_paused = true)]
    async fn stops_after_two_takeover_scan_retries() {
        let start = Instant::now();
        let mut attempts = 0;
        let result = scan_with_retry(|| {
            attempts += 1;
            ready(Err::<(), _>(StoreError::Unavailable(
                "fixture network error".into(),
            )))
        })
        .await;

        assert!(matches!(result, Err(StoreError::Unavailable(_))));
        assert_eq!(attempts, 3);
        assert_eq!(start.elapsed(), Duration::from_millis(350));
    }

    #[tokio::test(start_paused = true)]
    async fn bounds_the_time_spent_on_takeover_scan_retries() {
        let start = Instant::now();
        let mut attempts = 0;
        let result = scan_with_retry(|| {
            attempts += 1;
            let attempt = attempts;
            async move {
                if attempt == 1 {
                    Err::<(), _>(StoreError::Unavailable("fixture network error".into()))
                } else {
                    pending().await
                }
            }
        })
        .await;

        assert!(matches!(result, Err(StoreError::Unavailable(_))));
        assert_eq!(attempts, 2);
        assert_eq!(start.elapsed(), Duration::from_secs(1));
    }

    #[tokio::test(start_paused = true)]
    async fn does_not_retry_a_malformed_takeover_scan() {
        let start = Instant::now();
        let mut attempts = 0;
        let result = scan_with_retry(|| {
            attempts += 1;
            ready(Err::<(), _>(StoreError::Malformed("fixture record".into())))
        })
        .await;

        assert!(matches!(result, Err(StoreError::Malformed(_))));
        assert_eq!(attempts, 1);
        assert_eq!(start.elapsed(), Duration::ZERO);
    }
}
