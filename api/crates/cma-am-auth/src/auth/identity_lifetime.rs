//! Exact live verification receipts held only by their admitted consumers.
use std::{cell::RefCell, future::Future, sync::Arc, time::SystemTime};

use tokio::time::Instant;

use super::{
    identity::VerifiedSubject,
    identity_flight::{Epoch, TokenHash},
    verification_error::{
        ProviderVerificationError as Error, VerificationCause, VerificationFailure,
    },
    AuthState,
};

pub(super) struct VerificationLifetime {
    key: TokenHash,
    epoch: Epoch,
    expires_at: Option<SystemTime>,
    deadline: Option<Instant>,
}

impl VerificationLifetime {
    pub(super) fn new(
        key: TokenHash,
        epoch: Epoch,
        expiry: Option<SystemTime>,
    ) -> Result<Self, VerificationFailure> {
        let deadline = expiry
            .map(|expiry| {
                let remaining = expiry.duration_since(SystemTime::now()).map_err(|_| {
                    VerificationFailure::new(
                        Error::Rejected("identity evidence expired during verification".into()),
                        VerificationCause::ReceiptExpired,
                    )
                })?;
                Instant::now().checked_add(remaining).ok_or_else(|| {
                    VerificationFailure::new(
                        Error::Unavailable("identity expiry exceeds monotonic clock bounds".into()),
                        VerificationCause::ExpiryClockBounds,
                    )
                })
            })
            .transpose()?;
        Ok(Self {
            key,
            epoch,
            expires_at: expiry,
            deadline,
        })
    }

    pub(super) fn published(mut self, epoch: Epoch) -> Self {
        // Publication changes only the fence, never the validated deadline.
        self.epoch = epoch;
        self
    }

    pub(super) fn matches_key(&self, key: &TokenHash) -> bool {
        self.key == *key
    }

    fn failure(&self, auth: &AuthState) -> Option<VerificationCause> {
        if self
            .expires_at
            .is_some_and(|expiry| expiry <= SystemTime::now())
            || self
                .deadline
                .is_some_and(|deadline| Instant::now() >= deadline)
        {
            Some(VerificationCause::ConsumptionExpired)
        } else if !auth.identity_store.token_current(&self.key, &self.epoch) {
            Some(VerificationCause::ConsumptionEpochChanged)
        } else {
            None
        }
    }
}

pub(super) fn current(auth: &AuthState, evidence: &VerifiedSubject) -> bool {
    failure(auth, evidence).is_none()
}

/// Project the original monotonic deadline to a wall time without extending it.
pub(super) fn relay_expiry(evidence: &VerifiedSubject, now: SystemTime) -> Option<SystemTime> {
    let lifetime = evidence.verification.as_ref()?;
    let wall = lifetime.expires_at?;
    let monotonic = lifetime.deadline?;
    let remaining = monotonic.checked_duration_since(Instant::now())?;
    Some(now.checked_add(remaining)?.min(wall))
}

pub(super) fn failure(auth: &AuthState, evidence: &VerifiedSubject) -> Option<VerificationCause> {
    if evidence
        .token_expires_at
        .is_some_and(|expiry| expiry <= SystemTime::now())
    {
        Some(VerificationCause::ConsumptionExpired)
    } else {
        evidence
            .verification
            .as_ref()
            .and_then(|proof| proof.failure(auth))
    }
}

tokio::task_local! { static CURRENT: RefCell<Vec<Arc<VerifiedSubject>>>; }

pub(super) fn retain(evidence: &Arc<VerifiedSubject>) {
    // Only an already-admitted request owns this receipt. It is never entered
    // into a lookup table for a future request to discover or borrow.
    let _ = CURRENT.try_with(|receipts| receipts.borrow_mut().push(evidence.clone()));
}

pub(super) async fn scope<T, E>(
    auth: &AuthState,
    future: impl Future<Output = Result<Option<T>, E>>,
    expired: impl FnOnce() -> E,
) -> Result<Option<T>, E> {
    scope_with_receipts(auth, future, expired)
        .await
        .map(|resolved| resolved.map(|(result, _)| result))
}

pub(super) async fn scope_with_receipts<T, E>(
    auth: &AuthState,
    future: impl Future<Output = Result<Option<T>, E>>,
    expired: impl FnOnce() -> E,
) -> Result<Option<(T, Vec<Arc<VerifiedSubject>>)>, E> {
    CURRENT
        .scope(RefCell::new(Vec::new()), async {
            let Some(result) = future.await? else {
                return Ok(None);
            };
            let receipts = CURRENT.with(|receipts| receipts.borrow().clone());
            if receipts.iter().all(|receipt| current(auth, receipt)) {
                Ok(Some((result, receipts)))
            } else {
                tracing::debug!(parent: None, event = "identity_evidence_changed",
                "Live identity evidence changed or expired during authorization");
                Err(expired())
            }
        })
        .await
}

/// Request-local verification and standing evidence captured by HTTP ingress
/// middleware and dropped when the single request finishes; never cached across requests.
pub(super) struct RequestEvidence {
    auth: std::sync::Weak<AuthState>,
    bearer: Option<(TokenHash, Arc<VerifiedSubject>)>,
    api_bearer_custody: Option<super::persistence::ApiBearerCustody>,
    opening_standing: Option<layer2_core::account_deletion::OpeningAccountStanding>,
}

impl RequestEvidence {
    pub(super) fn capture(
        auth: &Arc<AuthState>,
        resolved: &super::RequestAuth,
        receipts: &[Arc<VerifiedSubject>],
        opening_standing: Option<layer2_core::account_deletion::OpeningAccountStanding>,
        api_bearer_custody: Option<super::persistence::ApiBearerCustody>,
    ) -> Option<Self> {
        let bearer = match (
            resolved.credential_source,
            resolved.delegated_credential.as_deref(),
        ) {
            (layer2_core::resource_access::CredentialSource::Independent { .. }, Some(token)) => {
                let key = auth.identity_store.key(token);
                receipts
                    .iter()
                    .rev()
                    .find(|evidence| {
                        evidence
                            .verification
                            .as_ref()
                            .is_some_and(|proof| proof.matches_key(&key))
                            && current(auth, evidence)
                    })
                    .cloned()
                    .map(|evidence| (key, evidence))
            }
            _ => None,
        };
        let api_bearer_custody = api_bearer_custody.filter(|_| bearer.is_some());
        if bearer.is_none() && opening_standing.is_none() {
            return None;
        }
        Some(Self {
            auth: Arc::downgrade(auth),
            bearer,
            api_bearer_custody,
            opening_standing,
        })
    }
}

tokio::task_local! { static REQUEST_EVIDENCE: RequestEvidence; }

pub(super) async fn run_with_request_evidence<T>(
    evidence: Option<RequestEvidence>,
    future: impl Future<Output = T>,
) -> T {
    match evidence {
        Some(evidence) => REQUEST_EVIDENCE.scope(evidence, future).await,
        None => future.await,
    }
}

pub(super) fn request_bearer_evidence(
    auth: &AuthState,
    credential: &str,
) -> Option<Arc<VerifiedSubject>> {
    let key = auth.identity_store.key(credential);
    REQUEST_EVIDENCE
        .try_with(|entry| {
            let owner = entry.auth.upgrade()?;
            if !std::ptr::eq(Arc::as_ptr(&owner), auth) {
                return None;
            }
            let (stored_key, evidence) = entry.bearer.as_ref()?;
            (*stored_key == key && current(auth, evidence)).then(|| evidence.clone())
        })
        .ok()
        .flatten()
}

pub(super) fn request_api_bearer_custody(
    auth: &AuthState,
    id: &super::persistence::SecretDigest,
) -> Option<super::persistence::ApiBearerCustody> {
    REQUEST_EVIDENCE
        .try_with(|entry| {
            let owner = entry.auth.upgrade()?;
            if !std::ptr::eq(Arc::as_ptr(&owner), auth) {
                return None;
            }
            let (_, evidence) = entry.bearer.as_ref()?;
            if !current(auth, evidence) {
                return None;
            }
            entry
                .api_bearer_custody
                .as_ref()
                .filter(|custody| custody.id == *id)
                .cloned()
        })
        .ok()
        .flatten()
}

pub(super) fn request_opening_standing_covers(
    auth: &AuthState,
    subject: &layer2_core::SubjectId,
) -> bool {
    REQUEST_EVIDENCE
        .try_with(|entry| {
            let Some(owner) = entry.auth.upgrade() else {
                return false;
            };
            std::ptr::eq(Arc::as_ptr(&owner), auth)
                && entry
                    .opening_standing
                    .as_ref()
                    .is_some_and(|opening| opening.covers(&auth.standing, subject))
        })
        .unwrap_or(false)
}
