//! One bounded retry sequence inside the existing verification single-flight.

use std::{
    borrow::Cow,
    sync::Arc,
    time::{Duration, SystemTime},
};
use tokio::sync::SemaphorePermit;
use tokio::time::{timeout_at, Instant};

use super::{
    identity::{self, VerifiedSubject},
    verification_error::{
        ProviderVerificationError as Error, VerificationCause, VerificationFailure,
    },
    AuthState, ProviderMetadata,
};

pub const DEADLINE: Duration = Duration::from_millis(2500);
pub(super) struct VerificationWindow {
    pub(super) start: Instant,
    pub(super) budget: Duration,
}
pub use super::inventory_admission::SubmissionDeadline;
const MIN_THROTTLE_BUDGET: Duration = Duration::from_millis(125);
const ATTEMPTS: u32 = 3;
pub(super) const MAX_VERIFICATIONS: usize = 64;

pub(super) fn capacity_failure() -> VerificationFailure {
    use super::verification_diagnostics::{record, Endpoint, Reason, Stage};
    let error = Error::Unavailable("identity verification capacity exhausted".into());
    record(
        Endpoint::Verification,
        Stage::Admission,
        Reason::VerificationCapacity,
        None,
        &error,
    );
    VerificationFailure::new(error, VerificationCause::Capacity)
}

pub(super) async fn verification_slot(
    auth: &AuthState,
    stop: Instant,
) -> Result<SemaphorePermit<'_>, VerificationFailure> {
    if let Ok(slot) = auth.verification_slots.try_acquire() {
        return Ok(slot);
    }
    // One bounded batch may wait inside the existing verification deadline.
    let _waiting = auth
        .verification_waiters
        .try_acquire()
        .map_err(|_| capacity_failure())?;
    timeout_at(stop, auth.verification_slots.acquire())
        .await
        .ok()
        .and_then(Result::ok)
        // A delayed task can see both the permit and the timer ready.
        .filter(|_| Instant::now() < stop)
        .ok_or_else(capacity_failure)
}

fn retry_delay(last: &Error, attempt: u32, remaining: Duration, sample: u8) -> Option<Duration> {
    let backoff = Duration::from_millis(40 << (attempt - 1));
    let (minimum, spread, check_budget) = match last {
        // Spread callers *after* the provider's floor. Taking max(hint, jittered
        // backoff) sends the whole batch back at the same instant.
        Error::RateLimited(hint) => (
            hint.remaining().max(backoff),
            Duration::from_millis(200),
            MIN_THROTTLE_BUDGET,
        ),
        _ => (
            backoff,
            Duration::from_millis(30),
            Duration::from_millis(750),
        ),
    };
    let slack = remaining.checked_sub(check_budget)?.checked_sub(minimum)?;
    if slack.is_zero() {
        return None;
    }
    let mut spread = spread.min(slack / 2);
    if attempt == 1 && minimum > backoff {
        // If the same throttle fits twice, leave a backoff window for the
        // final retry without synchronizing the first batch on a tight budget.
        if let Some(extra) = slack.checked_sub(minimum + check_budget) {
            spread = spread.min(extra.saturating_sub(backoff).max(backoff));
        }
    }
    Some(minimum + spread * u32::from(sample) / 255)
}

#[cfg(any(test, feature = "test-support"))]
pub async fn verify(
    auth: &AuthState,
    metadata: Option<&ProviderMetadata>,
    token: &str,
    expiry: Option<SystemTime>,
    expected_subject: Option<&str>,
    budget: Duration,
) -> Result<Arc<VerifiedSubject>, Error> {
    verify_detailed(auth, metadata, token, expiry, expected_subject, budget)
        .await
        .map_err(|failure| failure.error)
}

#[cfg(any(test, feature = "test-support"))]
pub(super) async fn verify_detailed(
    auth: &AuthState,
    metadata: Option<&ProviderMetadata>,
    token: &str,
    expiry: Option<SystemTime>,
    expected_subject: Option<&str>,
    budget: Duration,
) -> Result<Arc<VerifiedSubject>, VerificationFailure> {
    verify_detailed_with_profile(
        auth,
        metadata,
        token,
        expiry,
        expected_subject,
        VerificationWindow {
            start: Instant::now(),
            budget,
        },
        true,
    )
    .await
}

pub(super) async fn verify_detailed_with_profile(
    auth: &AuthState,
    metadata: Option<&ProviderMetadata>,
    token: &str,
    expiry: Option<SystemTime>,
    expected_subject: Option<&str>,
    window: VerificationWindow,
    need_profile: bool,
) -> Result<Arc<VerifiedSubject>, VerificationFailure> {
    use super::verification_diagnostics::{record, Endpoint, Reason, Stage};
    let VerificationWindow { start, budget } = window;
    let stop = start + budget.min(DEADLINE);
    let _slot = verification_slot(auth, stop).await?;
    let live_key = auth.identity_store.key(token);
    let token_epoch = auth.identity_store.token_epoch(&live_key).ok_or_else(|| {
        let error = Error::Unavailable("identity verification fence capacity exhausted".into());
        record(
            Endpoint::Verification,
            Stage::Admission,
            Reason::FenceCapacity,
            None,
            &error,
        );
        VerificationFailure::new(error, VerificationCause::FenceCapacity)
    })?;
    // Let an in-flight exchange use the full provider deadline. A shorter
    // caller budget still cancels the whole verification and fences evidence.
    let deadline = start + DEADLINE;
    let result = timeout_at(stop, async {
        let mut last = Error::Transient("deadline");
        for attempt in 0..ATTEMPTS {
            if attempt > 0 {
                let Some(delay) = retry_delay(
                    &last,
                    attempt,
                    stop.saturating_duration_since(Instant::now()),
                    uuid::Uuid::new_v4().as_bytes()[0],
                ) else {
                    return Err(last);
                };
                tokio::time::sleep(delay).await;
            }
            let started = Instant::now();
            let result = async {
                let metadata = match metadata {
                    Some(metadata) => Cow::Borrowed(metadata),
                    None => Cow::Owned(auth.verification_metadata_until(deadline).await?),
                };
                identity::verify_subject_expected(
                    auth,
                    &metadata,
                    token,
                    expected_subject,
                    deadline,
                    need_profile,
                    &token_epoch,
                )
                .await
                .map(|evidence| (evidence, metadata))
            }
            .await;
            match result {
                Err(error @ (Error::Transient(_) | Error::RateLimited(_))) => {
                    tracing::warn!(
                        event = "identity_verification_retry",
                        attempt = attempt + 1,
                        elapsed_ms = started.elapsed().as_millis() as u64,
                        reason = error.reason(),
                        "Identity verification attempt unavailable"
                    );
                    last = error;
                }
                result => return result,
            }
        }
        Err(last)
    })
    .await
    // An outer cancellation has no trustworthy endpoint phase. Only the
    // provider reader can classify a pre-response timeout as transient.
    .map(|result| result.map_err(VerificationFailure::from))
    .unwrap_or_else(|_| {
        let error = Error::Unavailable("identity verification deadline elapsed".into());
        record(
            Endpoint::Verification,
            Stage::Deadline,
            Reason::VerificationDeadline,
            None,
            &error,
        );
        Err(VerificationFailure::new(
            error,
            VerificationCause::VerificationDeadline,
        ))
    });
    let result = match result {
        Ok((mut evidence, metadata)) => {
            let expiry = [expiry, evidence.token_expires_at, evidence.api_expires_at]
                .into_iter()
                .flatten()
                .min();
            // Reject expired or unrepresentable evidence before publication.
            // Equivalent publications never borrow or refresh another lifetime.
            let lifetime = super::identity_lifetime::VerificationLifetime::new(
                live_key,
                token_epoch.clone(),
                expiry,
            )?;
            let stamp = auth.identity_store.evidence_stamp(
                &live_key,
                super::identity_evidence::EvidenceScope::new(auth, &metadata, token),
                &evidence,
            )?;
            let completed = auth
                .identity_store
                .finish_verification(&live_key, &token_epoch, &stamp)
                .ok_or_else(|| {
                    VerificationFailure::new(
                        Error::Unavailable(
                            "identity evidence invalidated during verification".into(),
                        ),
                        VerificationCause::PublicationEpochChanged,
                    )
                })?;
            evidence.verification = Some(lifetime.published(completed));
            Ok(Arc::new(evidence))
        }
        Err(error) => Err(error),
    };
    if let Err(failure) = &result {
        // A refusal revokes the credential. An inconclusive old lookup can
        // only invalidate the authority it captured before the provider call.
        if matches!(failure.error, Error::Rejected(_)) {
            auth.identity_store.invalidate_token(token);
        } else if failure.error.invalidates_evidence() {
            auth.identity_store
                .invalidate_epoch(&live_key, &token_epoch);
        }
    }
    result
}

pub(super) fn unavailable() -> layer2_core::StoreError {
    layer2_core::StoreError::Unavailable("identity_provider_unavailable".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::identity_throttle::RetryAfter;
    use reqwest::header::{HeaderMap, RETRY_AFTER};

    #[tokio::test(start_paused = true)]
    async fn queued_slot_ready_after_deadline_does_not_start_verification() {
        let auth = crate::auth::test_support::contract_auth(
            crate::http_projection_fixture::PROJECTION,
            "http://identity.invalid",
        );
        let held = auth.verification_slots.acquire_many(64).await.unwrap();
        let pending = verification_slot(&auth, Instant::now() + DEADLINE);
        tokio::pin!(pending);
        assert!(futures_util::poll!(&mut pending).is_pending());
        tokio::time::advance(DEADLINE + Duration::from_millis(1)).await;
        drop(held);
        assert!(matches!(
            pending.await,
            Err(VerificationFailure {
                cause: VerificationCause::Capacity,
                ..
            })
        ));
        assert_eq!(auth.verification_slots.available_permits(), 64);
        assert_eq!(auth.verification_waiters.available_permits(), 64);
    }

    #[tokio::test(start_paused = true)]
    async fn two_throttles_leave_room_for_a_final_live_check() {
        let mut headers = HeaderMap::new();
        headers.insert(RETRY_AFTER, "1".parse().unwrap());
        let limited = Error::RateLimited(RetryAfter::from_headers(&headers));
        for (first_ms, second_ms) in [(60, 65), (125, 125), (150, 150)] {
            let first = DEADLINE - Duration::from_millis(first_ms);
            let low = retry_delay(&limited, 1, first, 0).unwrap();
            let high = retry_delay(&limited, 1, first, u8::MAX).unwrap();
            assert!(high - low >= Duration::from_millis(40));
            for sample in 0..=u8::MAX {
                let wait = retry_delay(&limited, 1, first, sample).unwrap();
                assert!(wait >= Duration::from_secs(1));
                let second = first - wait - Duration::from_millis(second_ms);
                let wait = retry_delay(&limited, 2, second, u8::MAX)
                    .expect("a final live verification still fits the original deadline");
                assert!(wait >= Duration::from_secs(1));
                assert!(wait + MIN_THROTTLE_BUDGET < second);
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_single_remaining_retry_keeps_its_spread_and_respects_long_floors() {
        let mut headers = HeaderMap::new();
        headers.insert(RETRY_AFTER, "2".parse().unwrap());
        let limited = Error::RateLimited(RetryAfter::from_headers(&headers));
        let floor = Duration::from_secs(2);
        let slack = DEADLINE - floor - MIN_THROTTLE_BUDGET;
        for attempt in [1, 2] {
            assert_eq!(
                retry_delay(&limited, attempt, DEADLINE, u8::MAX),
                Some(floor + slack / 2)
            );
        }
        headers.insert(RETRY_AFTER, "3".parse().unwrap());
        let limited = Error::RateLimited(RetryAfter::from_headers(&headers));
        assert_eq!(retry_delay(&limited, 1, DEADLINE, 0), None);

        tokio::time::advance(Duration::from_secs(3)).await;
        let remaining = Duration::from_millis(400);
        let slack = remaining - MIN_THROTTLE_BUDGET - Duration::from_millis(40);
        assert_eq!(
            retry_delay(&limited, 1, remaining, u8::MAX),
            Some(Duration::from_millis(40) + slack / 2)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn simultaneous_throttles_spread_without_shortening_retry_after() {
        let mut headers = HeaderMap::new();
        headers.insert(RETRY_AFTER, "1".parse().unwrap());
        let limited = Error::RateLimited(RetryAfter::from_headers(&headers));
        let mut buckets = std::collections::BTreeSet::new();
        for sample in 0..100 {
            let delay = retry_delay(&limited, 1, DEADLINE, sample * 2).unwrap();
            assert!(delay >= Duration::from_secs(1));
            assert!(delay + MIN_THROTTLE_BUDGET < DEADLINE);
            buckets.insert(delay.as_millis() / 50);
        }
        assert!(buckets.len() >= 4, "a batch must not retry in lockstep");

        let tight = Duration::from_secs(1) + MIN_THROTTLE_BUDGET;
        assert_eq!(retry_delay(&limited, 1, tight, 0), None);
        let budget = tight + Duration::from_millis(10);
        let delay = retry_delay(&limited, 1, budget, u8::MAX).unwrap();
        assert!(delay >= Duration::from_secs(1) && delay + MIN_THROTTLE_BUDGET < budget);
    }
}
