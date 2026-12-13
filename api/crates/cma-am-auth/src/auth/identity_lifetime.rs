//! Exact live verification receipts held only by their admitted consumers.
use std::{
    cell::RefCell,
    future::Future,
    sync::{Arc, OnceLock},
    time::SystemTime,
};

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

type DeferredStandingOutcome = Result<
    Option<layer2_core::account_deletion::OpeningAccountStanding>,
    layer2_core::account_deletion::AccountDeletionError,
>;

struct DeferredStandingParts {
    source: Arc<dyn layer2_core::account_deletion::AccountStanding>,
    subject: layer2_core::SubjectId,
    task: tokio::task::JoinHandle<DeferredStandingOutcome>,
}

pub(super) struct DeferredStandingTask {
    source: Arc<dyn layer2_core::account_deletion::AccountStanding>,
    subject: layer2_core::SubjectId,
    task: Option<tokio::task::JoinHandle<DeferredStandingOutcome>>,
}

impl DeferredStandingTask {
    pub(super) fn new(
        source: Arc<dyn layer2_core::account_deletion::AccountStanding>,
        subject: layer2_core::SubjectId,
        task: tokio::task::JoinHandle<DeferredStandingOutcome>,
    ) -> Self {
        Self {
            source,
            subject,
            task: Some(task),
        }
    }

    pub(super) async fn into_audit_failure_response(mut self) -> axum::response::Response {
        let Some(handle) = self.task.take() else {
            return super::account_standing::unavailable();
        };
        match handle.await {
            Ok(Ok(Some(_))) => super::middleware::store_failure(),
            Ok(Ok(None)) => super::account_standing::deletion_problem(),
            Ok(Err(_)) | Err(_) => super::account_standing::unavailable(),
        }
    }

    fn into_parts(mut self) -> Option<DeferredStandingParts> {
        let task = self.task.take()?;
        Some(DeferredStandingParts {
            source: self.source.clone(),
            subject: self.subject.clone(),
            task,
        })
    }
}

impl Drop for DeferredStandingTask {
    fn drop(&mut self) {
        if let Some(handle) = self.task.take() {
            handle.abort();
        }
    }
}

#[derive(Clone)]
pub(super) struct PrefetchedApiBearerCheck {
    pub(super) custody: Result<Option<super::persistence::ApiBearerCustody>, ()>,
    pub(super) known_binding_key: Result<bool, ()>,
}

pub(super) struct PrefetchedApiBearerCustody {
    binding_checked: bool,
    resolved: tokio::sync::OnceCell<PrefetchedApiBearerCheck>,
    task: tokio::sync::Mutex<Option<tokio::task::JoinHandle<PrefetchedApiBearerCheck>>>,
}

impl Drop for PrefetchedApiBearerCustody {
    fn drop(&mut self) {
        if let Some(handle) = self.task.get_mut().take() {
            handle.abort();
        }
    }
}

impl PrefetchedApiBearerCustody {
    fn ready(custody: super::persistence::ApiBearerCustody) -> Arc<Self> {
        Arc::new(Self {
            binding_checked: false,
            resolved: tokio::sync::OnceCell::new_with(Some(PrefetchedApiBearerCheck {
                custody: Ok(Some(custody)),
                known_binding_key: Ok(false),
            })),
            task: tokio::sync::Mutex::new(None),
        })
    }

    fn spawned(handle: tokio::task::JoinHandle<PrefetchedApiBearerCheck>) -> Arc<Self> {
        Arc::new(Self {
            binding_checked: true,
            resolved: tokio::sync::OnceCell::new(),
            task: tokio::sync::Mutex::new(Some(handle)),
        })
    }

    pub(super) async fn resolve_check(&self) -> PrefetchedApiBearerCheck {
        self.resolved
            .get_or_init(|| async {
                let mut guard = self.task.lock().await;
                let Some(handle) = guard.as_mut() else {
                    return PrefetchedApiBearerCheck {
                        custody: Err(()),
                        known_binding_key: Err(()),
                    };
                };
                let output = handle.await;
                *guard = None;
                output.unwrap_or(PrefetchedApiBearerCheck {
                    custody: Err(()),
                    known_binding_key: Err(()),
                })
            })
            .await
            .clone()
    }

    async fn resolve(&self) -> Option<super::persistence::ApiBearerCustody> {
        self.resolve_check().await.custody.ok().flatten()
    }
}

pub(super) struct PostAuthDeferred {
    api_bearer_custody: Option<Arc<PrefetchedApiBearerCustody>>,
    standing: Option<DeferredStandingTask>,
}

impl PostAuthDeferred {
    pub(super) fn ready_custody(custody: Option<super::persistence::ApiBearerCustody>) -> Self {
        Self {
            api_bearer_custody: custody.map(PrefetchedApiBearerCustody::ready),
            standing: None,
        }
    }

    pub(super) fn spawned(
        standing: DeferredStandingTask,
        custody: Option<tokio::task::JoinHandle<PrefetchedApiBearerCheck>>,
    ) -> Self {
        Self {
            api_bearer_custody: custody.map(PrefetchedApiBearerCustody::spawned),
            standing: Some(standing),
        }
    }

    pub(super) fn spawned_custody(
        custody: Option<tokio::task::JoinHandle<PrefetchedApiBearerCheck>>,
    ) -> Self {
        Self {
            api_bearer_custody: custody.map(PrefetchedApiBearerCustody::spawned),
            standing: None,
        }
    }
}

/// Request-local verification and standing evidence captured by HTTP ingress
/// middleware and dropped when the single request finishes; never cached across requests.
pub(super) struct RequestEvidence {
    auth: std::sync::Weak<AuthState>,
    browser: Option<super::relay::BrowserRelayProof>,
    bearer: Option<(TokenHash, Arc<VerifiedSubject>)>,
    api_bearer_custody: Option<Arc<PrefetchedApiBearerCustody>>,
    opening_standing: Arc<OnceLock<layer2_core::account_deletion::OpeningAccountStanding>>,
    deferred_standing: Option<DeferredStandingTask>,
}

impl RequestEvidence {
    fn owner(&self, auth: &AuthState) -> Option<Arc<AuthState>> {
        self.auth
            .upgrade()
            .filter(|owner| std::ptr::eq(Arc::as_ptr(owner), auth))
    }

    pub(super) fn capture(
        auth: &Arc<AuthState>,
        resolved: &super::RequestAuth,
        receipts: &[Arc<VerifiedSubject>],
        browser: Option<super::relay::BrowserRelayProof>,
        opening_standing: Option<layer2_core::account_deletion::OpeningAccountStanding>,
        deferred: PostAuthDeferred,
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
        let api_bearer_custody = deferred.api_bearer_custody.filter(|_| bearer.is_some());
        let deferred_standing = deferred.standing;
        if browser.is_none()
            && bearer.is_none()
            && opening_standing.is_none()
            && deferred_standing.is_none()
        {
            return None;
        }
        let opening_lock = Arc::new(OnceLock::new());
        if let Some(opening) = opening_standing {
            let _ = opening_lock.set(opening);
        }
        Some(Self {
            auth: Arc::downgrade(auth),
            browser,
            bearer,
            api_bearer_custody,
            opening_standing: opening_lock,
            deferred_standing,
        })
    }
}

tokio::task_local! { static REQUEST_EVIDENCE: RequestEvidence; }

pub(super) async fn run_with_request_evidence(
    evidence: Option<RequestEvidence>,
    future: impl Future<Output = axum::response::Response>,
) -> axum::response::Response {
    match evidence {
        Some(mut evidence) => {
            if let Some(parts) = evidence
                .deferred_standing
                .take()
                .and_then(DeferredStandingTask::into_parts)
            {
                let published = evidence.opening_standing.clone();
                let (response, standing) = Box::pin(
                    layer2_core::resource_access::ResourceAccessService::scope_deferred_opening_standing(
                        parts.source,
                        parts.subject,
                        published,
                        parts.task,
                        REQUEST_EVIDENCE.scope(evidence, future),
                    ),
                )
                .await;
                return match standing {
                    Ok(Some(_)) => response,
                    Ok(None) => super::account_standing::deletion_problem(),
                    Err(_) => super::account_standing::unavailable(),
                };
            }
            REQUEST_EVIDENCE.scope(evidence, future).await
        }
        None => future.await,
    }
}

pub(super) fn request_browser_command(auth: &AuthState) -> Option<super::relay::BrowserRelayProof> {
    REQUEST_EVIDENCE
        .try_with(|entry| entry.owner(auth).and(entry.browser.clone()))
        .ok()
        .flatten()
}

pub(super) fn request_bearer_evidence(
    auth: &AuthState,
    credential: &str,
) -> Option<Arc<VerifiedSubject>> {
    let key = auth.identity_store.key(credential);
    REQUEST_EVIDENCE
        .try_with(|entry| {
            entry.owner(auth)?;
            let (stored_key, evidence) = entry.bearer.as_ref()?;
            (*stored_key == key && current(auth, evidence)).then(|| evidence.clone())
        })
        .ok()
        .flatten()
}

pub(super) async fn request_api_bearer_custody(
    auth: &AuthState,
    id: &super::persistence::SecretDigest,
) -> Option<super::persistence::ApiBearerCustody> {
    let (evidence, prefetched) = REQUEST_EVIDENCE
        .try_with(|entry| {
            entry.owner(auth)?;
            let (_, evidence) = entry.bearer.as_ref()?;
            if !current(auth, evidence) {
                return None;
            }
            let prefetched = entry.api_bearer_custody.as_ref()?.clone();
            Some((evidence.clone(), prefetched))
        })
        .ok()
        .flatten()?;
    let custody = prefetched.resolve().await?;
    (current(auth, &evidence) && custody.id == *id).then_some(custody)
}

pub(super) fn request_direct_api_bearer(
    auth: &AuthState,
    credential: &str,
) -> Option<(
    Arc<AuthState>,
    Arc<VerifiedSubject>,
    Arc<PrefetchedApiBearerCustody>,
)> {
    let key = auth.identity_store.key(credential);
    REQUEST_EVIDENCE
        .try_with(|entry| {
            let owner = entry.owner(auth)?;
            let (stored_key, evidence) = entry.bearer.as_ref()?;
            if *stored_key != key || !current(auth, evidence) {
                return None;
            }
            let prefetched = entry
                .api_bearer_custody
                .as_ref()
                .filter(|prefetched| prefetched.binding_checked)?
                .clone();
            Some((owner, evidence.clone(), prefetched))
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
            entry.owner(auth).is_some()
                && entry
                    .opening_standing
                    .get()
                    .is_some_and(|opening| opening.covers(&auth.standing, subject))
        })
        .unwrap_or(false)
}
