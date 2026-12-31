//! Verification flights and the read-only admission path for polling.

use std::collections::HashMap;
use std::sync::{Arc, Weak};
use std::time::Duration;

use tokio::sync::{Notify, OnceCell};
use tokio::time::{timeout_at, Instant};

use super::{
    identity::VerifiedSubject,
    identity_retry::VerificationWindow,
    persistence::SecretDigest,
    verification_error::{ProviderVerificationError, VerificationCause, VerificationFailure},
    AuthState, ProviderMetadata,
};

const PROVIDER_VERIFICATION_TIMEOUT: Duration = super::identity_retry::DEADLINE;
const MAX_VERIFICATION_FLIGHTS: usize = 256;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum BearerUse {
    Request,
    Read,
    Poll,
    Profile,
    Submission,
}

impl BearerUse {
    fn key(self, credential: &str) -> SecretDigest {
        let domain = match self {
            Self::Profile => "independent-bearer-profile-verification",
            Self::Read | Self::Poll | Self::Request | Self::Submission => {
                "independent-bearer-verification"
            }
        };
        SecretDigest::identify(domain, credential)
    }
}

/// A relative wait or the absolute deadline captured for a fresh browser check.
#[derive(Clone, Copy)]
pub(super) enum VerificationBudget {
    Relative(Duration),
    FreshBrowser(Instant),
}

#[derive(Default)]
pub struct VerificationFlight {
    result: OnceCell<Result<Arc<VerifiedSubject>, VerificationFailure>>,
    expedited: Notify,
    admitted: tokio::sync::watch::Sender<Option<tokio::time::Instant>>,
}

impl std::ops::Deref for VerificationFlight {
    type Target = OnceCell<Result<Arc<VerifiedSubject>, VerificationFailure>>;

    fn deref(&self) -> &Self::Target {
        &self.result
    }
}

impl VerificationFlight {
    pub(super) async fn resolve<F>(
        &self,
        auth: &AuthState,
        budget: VerificationBudget,
        usage: BearerUse,
        need_profile: bool,
        verify: impl FnOnce(VerificationWindow) -> F,
    ) -> (
        Result<Arc<VerifiedSubject>, VerificationFailure>,
        &'static str,
    )
    where
        F: std::future::Future<Output = Result<Arc<VerifiedSubject>, VerificationFailure>>,
    {
        let paced = usage != BearerUse::Request;
        // The command worker checks the credential again before deferred execution.
        let two_checks = need_profile || usage == BearerUse::Submission;
        if usage == BearerUse::Submission {
            super::inventory_admission::SubmissionDeadline::joining(&self.admitted);
        }
        if !paced {
            // A control sharing the bearer can start a queued read immediately.
            self.expedited.notify_one();
        }
        // Queuing reads must preserve the budget for a fresh provider verification.
        let admission_limit = if paced {
            super::inventory_admission::MAX_DELAY
        } else {
            Duration::ZERO
        };
        let led = std::sync::atomic::AtomicBool::new(false);
        let started = Instant::now();
        let deadline = match budget {
            VerificationBudget::Relative(timeout) => started + timeout,
            VerificationBudget::FreshBrowser(deadline) => deadline,
        };
        let verified = match timeout_at(
            deadline + admission_limit,
            self.result.get_or_init(|| async {
                led.store(true, std::sync::atomic::Ordering::Relaxed);
                let admission_started = Instant::now();
                let _inventory_permit = if paced {
                    Some(
                        auth.inventory_admission
                            .admit(&self.expedited, two_checks)
                            .await?,
                    )
                } else {
                    auth.inventory_admission.observe_interactive();
                    None
                };
                let admitted_at = Instant::now();
                self.admitted.send_if_modified(|admitted| {
                    if admitted.is_some() {
                        return false;
                    }
                    *admitted = Some(admitted_at);
                    true
                });
                let window = match budget {
                    VerificationBudget::Relative(timeout) => VerificationWindow {
                        start: if !paced && timeout == PROVIDER_VERIFICATION_TIMEOUT {
                            started
                        } else {
                            Instant::now()
                        },
                        budget: timeout,
                    },
                    VerificationBudget::FreshBrowser(deadline) => VerificationWindow {
                        start: deadline - PROVIDER_VERIFICATION_TIMEOUT
                            + browser_admission_credit(
                                admitted_at.saturating_duration_since(admission_started),
                                admission_limit,
                            ),
                        budget: PROVIDER_VERIFICATION_TIMEOUT,
                    },
                };
                verify(window).await
            }),
        )
        .await
        {
            Ok(result) => result.clone(),
            Err(_) => {
                let error = ProviderVerificationError::Unavailable(
                    "identity caller deadline elapsed".into(),
                );
                use super::verification_diagnostics::{record, Endpoint, Reason, Stage};
                record(
                    Endpoint::Verification,
                    Stage::Deadline,
                    Reason::CallerDeadline,
                    None,
                    &error,
                );
                Err(VerificationFailure::new(
                    error,
                    VerificationCause::CallerDeadline,
                ))
            }
        };
        let source = if led.load(std::sync::atomic::Ordering::Relaxed) {
            "led"
        } else {
            "shared"
        };
        super::identity_observations::resolution(source);
        (verified, source)
    }
}

// formal: core — Credit exactly the observed admission wait, capped by the allowance. | rules::browser_admission_wait_fits
fn browser_admission_credit(waited: Duration, allowance: Duration) -> Duration {
    if crate::rules::browser_admission_wait_fits(waited.as_nanos(), allowance.as_nanos()) {
        waited
    } else {
        allowance
    }
}

#[derive(Default)]
pub(super) struct VerificationFlights {
    polling: super::polling::Receipts<SecretDigest>,
    #[cfg(not(test))]
    entries: std::sync::Mutex<HashMap<SecretDigest, Weak<VerificationFlight>>>,
    #[cfg(test)]
    entries: tokio::sync::Mutex<HashMap<SecretDigest, Weak<VerificationFlight>>>,
}

impl VerificationFlights {
    // After sign-in a caller must not join a check fenced by the old login.
    // Callers already holding it still observe that check's original result.
    pub(super) async fn detach(&self, credential: &str) {
        self.polling.forget(&BearerUse::Read.key(credential));
        let keys = [BearerUse::Request, BearerUse::Profile].map(|usage| usage.key(credential));
        #[cfg(not(test))]
        let mut entries = self.entries.lock().expect("bearer verification flights");
        #[cfg(test)]
        let mut entries = self.entries.lock().await;
        for key in keys {
            entries.remove(&key);
        }
    }
}

fn acquire_flight(
    entries: &mut HashMap<SecretDigest, Weak<VerificationFlight>>,
    key: &SecretDigest,
) -> Arc<VerificationFlight> {
    if let Some(flight) = entries.get(key).and_then(Weak::upgrade) {
        if !flight.result.initialized() {
            return flight;
        }
    }
    if entries.len() >= MAX_VERIFICATION_FLIGHTS {
        entries.retain(|_, flight| flight.strong_count() > 0);
    }
    let flight = Arc::new(VerificationFlight::default());
    if entries.len() < MAX_VERIFICATION_FLIGHTS || entries.contains_key(key) {
        entries.insert(key.clone(), Arc::downgrade(&flight));
    }
    flight
}

fn release_flight(
    entries: &mut HashMap<SecretDigest, Weak<VerificationFlight>>,
    key: &SecretDigest,
    flight: &Arc<VerificationFlight>,
) {
    if entries
        .get(key)
        .is_some_and(|current| current.ptr_eq(&Arc::downgrade(flight)))
    {
        entries.remove(key);
    }
}

#[cfg(not(test))]
impl VerificationFlights {
    fn acquire(&self, key: &SecretDigest) -> Arc<VerificationFlight> {
        acquire_flight(
            &mut self.entries.lock().expect("bearer verification flights"),
            key,
        )
    }

    fn release(&self, key: &SecretDigest, flight: &Arc<VerificationFlight>) {
        release_flight(
            &mut self.entries.lock().expect("bearer verification flights"),
            key,
            flight,
        );
    }
}

#[cfg(test)]
impl VerificationFlights {
    async fn acquire(&self, key: &SecretDigest) -> Arc<VerificationFlight> {
        acquire_flight(&mut *self.entries.lock().await, key)
    }

    async fn release(&self, key: &SecretDigest, flight: &Arc<VerificationFlight>) {
        release_flight(&mut *self.entries.lock().await, key, flight);
    }
}

pub(super) async fn verify_subject(
    auth: &AuthState,
    metadata: &ProviderMetadata,
    credential: &str,
) -> Result<Arc<VerifiedSubject>, ProviderVerificationError> {
    verify_with_timeout(auth, metadata, credential, PROVIDER_VERIFICATION_TIMEOUT).await
}

async fn verify_with_timeout(
    auth: &AuthState,
    metadata: &ProviderMetadata,
    credential: &str,
    timeout: Duration,
) -> Result<Arc<VerifiedSubject>, ProviderVerificationError> {
    verify_optional_metadata(
        auth,
        Some(metadata),
        credential,
        timeout,
        BearerUse::Request,
    )
    .await
    .map_err(|failure| failure.error)
}

pub(super) async fn verify_subject_detailed(
    auth: &AuthState,
    metadata: &ProviderMetadata,
    credential: &str,
) -> Result<Arc<VerifiedSubject>, VerificationFailure> {
    verify_optional_metadata(
        auth,
        Some(metadata),
        credential,
        PROVIDER_VERIFICATION_TIMEOUT,
        BearerUse::Request,
    )
    .await
}

pub(super) async fn verify_request(
    auth: &AuthState,
    credential: &str,
    usage: BearerUse,
) -> Result<Arc<VerifiedSubject>, ProviderVerificationError> {
    let polling = &auth.bearer_verifications.polling;
    let key = BearerUse::Read.key(credential);
    if usage == BearerUse::Poll {
        if let Some(evidence) = polling.get(auth, &key) {
            super::identity_lifetime::retain(&evidence);
            super::identity_observations::resolution("local_read");
            return Ok(evidence);
        }
    }
    verify_optional_metadata(auth, None, credential, PROVIDER_VERIFICATION_TIMEOUT, usage)
        .await
        .inspect_err(|failure| {
            polling.forget(&key);
            use layer2_core::dependency_diagnostics::{Dependency, Failure, Reason};
            let reason = match failure.cause {
                VerificationCause::PublicationEpochChanged
                | VerificationCause::ConsumptionEpochChanged => Reason::AuthorityChanged,
                VerificationCause::ConsumptionExpired => Reason::CredentialExpired,
                VerificationCause::ExpiryClockBounds => Reason::InvalidEvidence,
                _ => return failure.record_local_cause(),
            };
            Failure::new(Dependency::Local, reason).record();
        })
        .map_err(|failure| failure.error)
}

async fn verify_optional_metadata(
    auth: &AuthState,
    metadata: Option<&ProviderMetadata>,
    credential: &str,
    timeout: Duration,
    usage: BearerUse,
) -> Result<Arc<VerifiedSubject>, VerificationFailure> {
    let started = tokio::time::Instant::now();
    let key = usage.key(credential);
    #[cfg(not(test))]
    let flight = auth.bearer_verifications.acquire(&key);
    #[cfg(test)]
    let flight = auth.bearer_verifications.acquire(&key).await;
    let profile = usage == BearerUse::Profile;
    let (verified, source) = flight
        .resolve(
            auth,
            VerificationBudget::Relative(timeout),
            usage,
            profile,
            |window| {
                super::identity_retry::verify_detailed_with_profile(
                    auth, metadata, credential, None, None, window, profile,
                )
            },
        )
        .await;
    if flight.result.initialized() {
        #[cfg(not(test))]
        auth.bearer_verifications.release(&key, &flight);
        #[cfg(test)]
        auth.bearer_verifications.release(&key, &flight).await;
    }
    verified.and_then(|evidence| {
        if let Some(cause) = super::identity_lifetime::failure(auth, &evidence) {
            return Err(VerificationFailure::new(
                ProviderVerificationError::Unavailable(
                    "identity evidence changed before consumption".into(),
                ),
                cause,
            ));
        }
        // Only the request that led the live check can seed a personal poll.
        // A later waiter must not shift the receipt's original deadline.
        if metadata.is_none() && source == "led" {
            let read_key = if profile {
                BearerUse::Read.key(credential)
            } else {
                key
            };
            auth.bearer_verifications
                .polling
                .remember(auth, read_key, started, &evidence);
        }
        super::identity_lifetime::retain(&evidence);
        Ok(evidence)
    })
}

#[cfg(test)]
#[path = "bearer_authorization_tests.rs"]
mod tests;
