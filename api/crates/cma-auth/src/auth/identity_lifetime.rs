//! Exact live verification receipts held only by their admitted consumers.
use std::{
    cell::RefCell,
    future::Future,
    sync::{Arc, OnceLock},
    time::SystemTime,
};

use tokio::time::Instant;

use crate::{
    account_access_rules::optional_expiry_live,
    credential_claims::{bearer_receipt_key_matches, verification_remaining},
    standing_rules::{request_evidence_needed, retained_request_receipt},
};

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
    // formal: core — Keep the exact observed duration before converting it into a Tokio deadline. | credential_claims::verification_remaining
    pub(super) fn new(
        key: TokenHash,
        epoch: Epoch,
        expiry: Option<SystemTime>,
    ) -> Result<Self, VerificationFailure> {
        let remaining = verification_remaining(
            expiry.map(|expiry| expiry.duration_since(SystemTime::now())),
        )
        .map_err(|_| {
            VerificationFailure::new(
                Error::Rejected("identity evidence expired during verification".into()),
                VerificationCause::ReceiptExpired,
            )
        })?;
        let deadline = remaining
            .map(|remaining| {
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

    // formal: core — Project the digest field of the clock and epoch receipt into the equality rule. | credential_claims::bearer_receipt_key_matches
    pub(super) fn matches_key(&self, key: &TokenHash) -> bool {
        crate::credential_claims::bearer_receipt_key_matches(&self.key, key)
    }

    // formal: core — Check each clock observation before asking the identity store for the retained epoch. | account_access_rules::optional_expiry_live
    fn failure(&self, auth: &AuthState) -> Option<VerificationCause> {
        if !optional_expiry_live(self.expires_at.map(|expiry| {
            expiry
                .duration_since(SystemTime::now())
                .ok()
                .map(|left| left.as_nanos())
        })) || !optional_expiry_live(self.deadline.map(|deadline| {
            deadline
                .checked_duration_since(Instant::now())
                .map(|left| left.as_nanos())
        })) {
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

// formal: core — Refuse a token at the wall deadline before checking its retained epoch. | account_access_rules::optional_expiry_live
pub(super) fn failure(auth: &AuthState, evidence: &VerifiedSubject) -> Option<VerificationCause> {
    if !optional_expiry_live(evidence.token_expires_at.map(|expiry| {
        expiry
            .duration_since(SystemTime::now())
            .ok()
            .map(|left| left.as_nanos())
    })) {
        Some(VerificationCause::ConsumptionExpired)
    } else {
        evidence
            .verification
            .as_ref()
            .and_then(|proof| proof.failure(auth))
    }
}

tokio::task_local! { static CURRENT: RefCell<Vec<Arc<VerifiedSubject>>>; }
tokio::task_local! { static COMMAND_STORE: Arc<dyn super::identity_flight::IdentityStore>; }

/// Restrict credential reuse to the provider checks inside this one attempt.
/// The ordinary receipt scope checks expiry and revocation again on return.
pub(super) async fn command_scope<T, E>(
    auth: &AuthState,
    future: impl Future<Output = Result<T, E>>,
    expired: impl Fn() -> E,
) -> Result<T, E> {
    COMMAND_STORE
        .scope(
            auth.identity_store.clone(),
            scope(auth, async { future.await.map(Some) }, &expired),
        )
        .await?
        .ok_or_else(expired)
}

// formal: core — Keep task-local receipt selection in the same Arc identity store, applying the key rule before the clock and epoch checks. | credential_claims::command_receipt_candidate
pub(super) fn command_subject(auth: &AuthState, credential: &str) -> Option<Arc<VerifiedSubject>> {
    if !COMMAND_STORE
        .try_with(|store| Arc::ptr_eq(store, &auth.identity_store))
        .ok()?
    {
        return None;
    }
    let key = auth.identity_store.key(credential);
    CURRENT
        .try_with(|receipts| {
            receipts
                .borrow()
                .iter()
                .find(|subject| {
                    crate::credential_claims::command_receipt_candidate(
                        &key,
                        subject.verification.as_ref().map(|proof| &proof.key),
                    ) && current(auth, subject)
                })
                .cloned()
        })
        .ok()
        .flatten()
}

pub(super) fn retain(evidence: &Arc<VerifiedSubject>) {
    // Check the same receipt again after the request's remaining authorization IO.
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

// formal: core — Recheck task-local receipts in their original order before applying the publication rule. | credential_claims::scope_receipt_publication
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
            let first_failure = receipts.iter().position(|receipt| !current(auth, receipt));
            let release = crate::credential_claims::scope_receipt_publication(
                result,
                receipts,
                first_failure,
            );
            if release.publish {
                Ok(Some((release.value, release.receipts)))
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

    pub(super) fn on_submission(
        source: Arc<dyn layer2_core::account_deletion::AccountStanding>,
        subject: layer2_core::SubjectId,
    ) -> Self {
        Self {
            source,
            subject,
            task: None,
        }
    }

    // formal: core — Resolve the scheduled or fresh standing read and apply its verdict before publishing the audit failure. | standing_rules::opening_standing_verdict
    pub(super) async fn into_audit_failure_response(
        mut self,
        auth: &super::AuthState,
    ) -> axum::response::Response {
        use layer2_core::account_deletion::{AccountDeletionError, OpeningAccountStanding};
        let result = match self.task.take() {
            Some(handle) => handle
                .await
                .unwrap_or(Err(AccountDeletionError::Unavailable)),
            None => OpeningAccountStanding::check(&self.source, &self.subject).await,
        };
        use crate::standing_rules::{opening_standing_verdict, StandingVerdict};
        match opening_standing_verdict(&result) {
            StandingVerdict::Allow => super::middleware::store_failure(),
            StandingVerdict::Erasing => auth.deletion_problem(),
            StandingVerdict::Unavailable => super::account_standing::unavailable(),
        }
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
    retained: Option<Arc<VerifiedSubject>>,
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
        // A cookie receipt must never authorize independent bearer operations.
        let retained = retained_request_receipt(
            &resolved.credential_source,
            resolved.delegated_credential.as_deref(),
            receipts,
        )
        .cloned();
        let api_bearer_custody = deferred.api_bearer_custody.filter(|_| bearer.is_some());
        let deferred_standing = deferred.standing;
        if !request_evidence_needed(
            browser.as_ref(),
            bearer.as_ref(),
            retained.as_ref(),
            opening_standing.as_ref(),
            deferred_standing.as_ref(),
        ) {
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
            retained,
            api_bearer_custody,
            opening_standing: opening_lock,
            deferred_standing,
        })
    }
}

tokio::task_local! { static REQUEST_EVIDENCE: RequestEvidence; }

// formal: core — Run the scoped request and use the final deferred standing verdict to select its response. | standing_rules::opening_standing_verdict
pub(super) async fn run_with_request_evidence(
    auth: &super::AuthState,
    evidence: Option<RequestEvidence>,
    future: impl Future<Output = axum::response::Response>,
) -> axum::response::Response {
    use crate::standing_rules::{opening_standing_verdict, StandingVerdict};
    match evidence {
        Some(mut evidence) => {
            if let Some(mut parts) = evidence.deferred_standing.take() {
                let published = evidence.opening_standing.clone();
                let (response, standing) = Box::pin(
                    layer2_core::resource_access::ResourceAccessService::scope_deferred_opening_standing(
                        parts.source.clone(),
                        parts.subject.clone(),
                        published,
                        parts.task.take(),
                        REQUEST_EVIDENCE.scope(evidence, future),
                    ),
                )
                .await;
                return match opening_standing_verdict(&standing) {
                    StandingVerdict::Allow => response,
                    StandingVerdict::Erasing => auth.deletion_problem(),
                    StandingVerdict::Unavailable => super::account_standing::unavailable(),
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

// formal: core — Read the owning task's receipt and require its exact credential key before the current-store check. | credential_claims::bearer_receipt_key_matches
pub(super) fn request_bearer_evidence(
    auth: &AuthState,
    credential: &str,
) -> Option<Arc<VerifiedSubject>> {
    let key = auth.identity_store.key(credential);
    REQUEST_EVIDENCE
        .try_with(|entry| {
            entry.owner(auth)?;
            let (stored_key, evidence) = entry.bearer.as_ref()?;
            (bearer_receipt_key_matches(stored_key, &key) && current(auth, evidence))
                .then(|| evidence.clone())
        })
        .ok()
        .flatten()
}

pub(super) fn organization_choices_evidence(
    auth: &AuthState,
    credential: &str,
) -> Option<Arc<VerifiedSubject>> {
    let retained = REQUEST_EVIDENCE
        .try_with(|entry| {
            entry.owner(auth)?;
            entry.retained.clone()
        })
        .ok()
        .flatten();
    match retained {
        Some(evidence) => {
            let key = auth.identity_store.key(credential);
            let proof = evidence.verification.as_ref()?;
            (proof.matches_key(&key) && current(auth, &evidence)).then_some(evidence)
        }
        None => request_bearer_evidence(auth, credential),
    }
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
    (current(auth, &evidence) && bearer_receipt_key_matches(custody.id.as_bytes(), id.as_bytes()))
        .then_some(custody)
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
            if !bearer_receipt_key_matches(stored_key, &key) || !current(auth, evidence) {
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
