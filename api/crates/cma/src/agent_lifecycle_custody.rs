use super::*;
use crate::{agent_manager::shard_router::DispatchRouting, store::LifecycleTakeover};
use layer2_core::StoreError;
use std::future::Future;
use tokio::time::{sleep, timeout_at, Instant};

const TAKEOVER_RETRY_BUDGET: Duration = Duration::from_secs(1);
const TAKEOVER_RETRY_DELAYS: [Duration; 2] =
    [Duration::from_millis(100), Duration::from_millis(250)];

pub(super) struct LifecycleRouting {
    member: String,
    routing: DispatchRouting,
    profiles: Arc<crate::store::MongoProfileStore>,
}

impl InlineAgentLifecycle {
    pub(crate) fn install_lifecycle_routing(
        &self,
        member: &str,
        routing: DispatchRouting,
        profiles: Arc<crate::store::MongoProfileStore>,
    ) -> Result<Arc<tokio::sync::Notify>, String> {
        self.custody
            .set(LifecycleRouting {
                member: member.to_owned(),
                routing,
                profiles,
            })
            .map_err(|_| "Agent lifecycle routing already installed".to_owned())?;
        Ok(Arc::clone(&self.takeover_wake))
    }

    pub(super) fn lifecycle_member(&self) -> Result<&str, StoreError> {
        let member = self.custody.get().map(|custody| custody.member.as_str());
        #[cfg(test)]
        let member = member.or(Some("lifecycle-fixture-member"));
        member
            .ok_or_else(|| StoreError::Unavailable("Agent lifecycle routing is unavailable".into()))
    }

    pub(super) fn lifecycle_profiles(
        &self,
        owner: &SubjectId,
        lease: &LifecycleLease,
    ) -> Arc<PrivateProfileCreationService> {
        match self.custody.get() {
            Some(custody) => self
                .profiles
                .with_store(Arc::new(custody.profiles.for_lifecycle(owner, lease))),
            None => Arc::clone(&self.profiles),
        }
    }

    pub(super) fn child_admission_token<'a>(&self, lease: &'a LifecycleLease) -> Option<&'a str> {
        self.custody.get().map(|_| lease.token.as_str())
    }

    pub(super) async fn lost_lifecycle_claims(&self) -> Result<Vec<LifecycleTakeover>, StoreError> {
        scan_with_retry(|| self.scan_lost_lifecycle_claims()).await
    }

    async fn scan_lost_lifecycle_claims(&self) -> Result<Vec<LifecycleTakeover>, StoreError> {
        let Some((view, live)) = self.custody.get().and_then(|c| c.routing.lifecycle_scope())
        else {
            return Ok(Vec::new());
        };
        self.operations
            .discover_lost_claims(live, view.my_assigned_buckets(), view.is_rank_zero())
            .await
    }

    pub(super) async fn take_over_lifecycle(
        &self,
        claim: &LifecycleTakeover,
    ) -> Result<Option<crate::store::LifecycleRecord>, StoreError> {
        let Some(custody) = self.custody.get() else {
            return Ok(None);
        };
        let Some((view, live)) = custody.routing.lifecycle_scope() else {
            return Ok(None);
        };
        let assigned = claim.shard_id.map_or_else(
            || view.is_rank_zero(),
            |shard| view.my_assigned_buckets().binary_search(&shard).is_ok(),
        );
        if !assigned || live.contains(&claim.holder) {
            return Ok(None);
        }
        self.operations
            .take_over_verified_lifecycle(claim, &custody.member)
            .await
    }
}

async fn scan_with_retry<T, F>(mut scan: impl FnMut() -> F) -> Result<T, StoreError>
where
    F: Future<Output = Result<T, StoreError>>,
{
    let mut failure = match scan().await {
        Err(error @ StoreError::Unavailable(_)) => error,
        result => return result,
    };

    // A membership notification can arrive once for a lost incarnation.
    // Keep its scan alive briefly after a storage failure. Each attempt
    // revalidates the current routing view before reading the store.
    let deadline = Instant::now() + TAKEOVER_RETRY_BUDGET;
    for delay in TAKEOVER_RETRY_DELAYS {
        tracing::debug!(error = %failure, ?delay, "Retrying Agent lifecycle takeover discovery");
        match timeout_at(deadline, async {
            sleep(delay).await;
            scan().await
        })
        .await
        {
            Ok(Err(error @ StoreError::Unavailable(_))) => failure = error,
            Ok(result) => return result,
            Err(_) => {
                return Err(StoreError::Unavailable(
                    "Agent lifecycle takeover discovery retry deadline elapsed".into(),
                ));
            }
        }
    }
    Err(failure)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::{pending, ready};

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
