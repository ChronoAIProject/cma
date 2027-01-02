//! Request-local cookie authority, fenced against concurrent token replacement.

use std::collections::HashMap;
use std::sync::{Arc, Weak};
use std::time::{Duration, SystemTime};

use super::bearer_authorization::{BearerUse, VerificationBudget};
use crate::access_renewal::{verification_step, VerificationPoint, VerificationStep};
use layer2_core::{Authorization, StoreError, SubjectId};
use tokio::sync::Mutex;

use super::{
    identity,
    permissions::PermissionEvidence,
    persistence::{DurableSubjectTokens, SecretDigest, SubjectAuthState},
    verification_error::{ProviderVerificationError, VerificationCause, VerificationFailure},
    AuthState, RequestAuth,
};

pub const PROVIDER_VERIFICATION_TIMEOUT: Duration = super::identity_retry::DEADLINE;
pub const MAX_VERIFICATION_FLIGHTS: usize = 256;
pub use super::bearer_authorization::VerificationFlight;

pub(super) struct BrowserVerification {
    pub(super) key: VerificationKey,
    pub(super) evidence: Arc<identity::VerifiedSubject>,
}

#[derive(Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerificationKey {
    subject: SubjectId,
    incarnation: String,
    pub generation: u64,
    access: [u8; 32],
    pub(super) expires_at: SystemTime,
}

impl VerificationKey {
    pub fn new(state: &SubjectAuthState, tokens: &DurableSubjectTokens) -> Self {
        Self::for_request(state, tokens, true)
    }

    fn for_request(
        state: &SubjectAuthState,
        tokens: &DurableSubjectTokens,
        need_profile: bool,
    ) -> Self {
        // A session lookup must never join a flight that omits userinfo.
        let domain = if need_profile {
            "cookie-verification"
        } else {
            "cookie-read-verification"
        };
        Self {
            subject: state.subject.clone(),
            incarnation: state.incarnation.clone(),
            generation: state.token_generation,
            access: *SecretDigest::identify(domain, tokens.access_token.expose()).as_bytes(),
            expires_at: tokens.expires_at,
        }
    }
}

#[derive(Default)]
pub struct VerificationFlights {
    polling: super::polling::Receipts<VerificationKey>,
    entries: Mutex<HashMap<VerificationKey, Weak<VerificationFlight>>>,
}

impl VerificationFlights {
    #[cfg(feature = "test-support")]
    pub async fn fixture_entries(
        &self,
    ) -> tokio::sync::MutexGuard<'_, HashMap<VerificationKey, Weak<VerificationFlight>>> {
        self.entries.lock().await
    }

    pub async fn acquire(&self, key: &VerificationKey) -> Arc<VerificationFlight> {
        let mut entries = self.entries.lock().await;
        entries.retain(|_, flight| flight.strong_count() > 0);
        if let Some(flight) = entries.get(key).and_then(Weak::upgrade) {
            if !flight.initialized() {
                return flight;
            }
        }
        let flight = Arc::new(VerificationFlight::default());
        if entries.len() < MAX_VERIFICATION_FLIGHTS || entries.contains_key(key) {
            entries.insert(key.clone(), Arc::downgrade(&flight));
        }
        flight
    }

    pub async fn release(&self, key: &VerificationKey, flight: &Arc<VerificationFlight>) {
        let mut entries = self.entries.lock().await;
        if entries
            .get(key)
            .is_some_and(|current| current.ptr_eq(&Arc::downgrade(flight)))
        {
            entries.remove(key);
        }
    }
}

pub async fn request_for_cookie(
    auth: &AuthState,
    owner: &SubjectId,
    state: SubjectAuthState,
) -> Result<RequestAuth, StoreError> {
    request_with_timeout(auth, owner, state, PROVIDER_VERIFICATION_TIMEOUT).await
}

/// Live cookie verification with explicit refusal and no fallback. Browser
/// callers require sign-in on refusal; command/portal callers map it to revocation.
pub async fn request_for_browser_cookie(
    auth: &AuthState,
    owner: &SubjectId,
    state: SubjectAuthState,
) -> Result<Option<RequestAuth>, StoreError> {
    verify_with_timeout(auth, owner, state, PROVIDER_VERIFICATION_TIMEOUT).await
}

pub async fn request_with_timeout(
    auth: &AuthState,
    owner: &SubjectId,
    state: SubjectAuthState,
    timeout: Duration,
) -> Result<RequestAuth, StoreError> {
    verify_with_timeout(auth, owner, state, timeout)
        .await?
        .ok_or_else(unavailable)
}

pub async fn verify_with_timeout(
    auth: &AuthState,
    owner: &SubjectId,
    state: SubjectAuthState,
    timeout: Duration,
) -> Result<Option<RequestAuth>, StoreError> {
    verify_status(auth, owner, &state, timeout)
        .await
        .map(|(request, _)| request)
        .map_err(CustodyError::into_store)
}

// formal: blocked — Verify once, reread the successor on changed custody and check expiry again before adopting it. | async, HTTP | Decided by access_renewal::verification_step and access_gap::recheck_handle with access_renewal::renewal_source, person_access::complete_row and fencing::SubjectFencing::validate. | auth::person_access::tests::renewal_tests::a_submission_cannot_adopt_a_successor_after_the_assertion_expires
pub(super) async fn verify_submission(
    auth: &AuthState,
    owner: &SubjectId,
    state: &mut SubjectAuthState,
    expires_at: SystemTime,
) -> Result<(Option<RequestAuth>, Option<u16>), StoreError> {
    use crate::person_access::Renewal;
    let started = tokio::time::Instant::now();
    let result = verify_status(auth, owner, state, PROVIDER_VERIFICATION_TIMEOUT).await;
    let step = verification_step(VerificationPoint::Submission {
        changed: matches!(result, Err(CustodyError::Changed)),
        handle: state.renewal() == Renewal::Handle,
    });
    if step == VerificationStep::Return {
        return result.map_err(CustodyError::into_store);
    }
    let next = auth.store.subject(owner).await?.ok_or_else(unavailable)?;
    next.validate()?;
    let now = SystemTime::now();
    // access_gap::recheck_handle compares continuity without exposing the handle or its key.
    let successor = crate::access_gap::recheck_handle(
        next.subject == *owner,
        next.incarnation == state.incarnation,
        next.access_handle == state.access_handle,
        state.token_generation,
        next.token_generation,
    );
    let left = PROVIDER_VERIFICATION_TIMEOUT.checked_sub(started.elapsed());
    let step = verification_step(VerificationPoint::Successor {
        owner: state.subject == *owner,
        handle: next.renewal() == Renewal::Handle,
        successor,
        live: expires_at > now,
        usable: next.usable_tokens(now).is_some(),
        budget: left.is_some(),
    });
    if step != VerificationStep::Verify {
        return Err(unavailable());
    }
    let result = verify_status(auth, owner, &next, left.ok_or_else(unavailable)?)
        .await
        .map_err(CustodyError::into_store)?;
    let step = verification_step(VerificationPoint::Verified {
        live: expires_at > SystemTime::now(),
    });
    if step != VerificationStep::Return {
        return Err(unavailable());
    }
    *state = next;
    Ok(result)
}

// formal: blocked — Verify the cookie before checking current custody and retaining evidence. | async, MongoDB | Decided by access_renewal::verification_step. | auth::person_access::tests::press_tests::a_job_rechecks_a_concurrently_renewed_handle_once_but_cannot_adopt_a_new_sign_in
pub(super) async fn verify_status(
    auth: &AuthState,
    owner: &SubjectId,
    state: &SubjectAuthState,
    timeout: Duration,
) -> Result<(Option<RequestAuth>, Option<u16>), CustodyError> {
    let mut status = None;
    let mut receipt = None;
    let request = verify_cookie(
        auth,
        owner,
        state,
        VerificationBudget::Relative(timeout),
        BearerUse::Request,
        &mut receipt,
        &mut status,
    )
    .await?;
    match verification_step(VerificationPoint::Custody {
        delegated: request
            .as_ref()
            .is_some_and(|request| request.delegated_credential.is_some()),
        request: request.is_some(),
        receipt: receipt.is_some(),
    }) {
        VerificationStep::Check => current_custody(auth, state).await?,
        VerificationStep::Require => require_current_custody(auth, state).await?,
        _ => {}
    }
    if let Some(receipt) = receipt {
        check_evidence_lifetime(auth, &receipt.evidence)?;
        super::identity_lifetime::retain(&receipt.evidence);
    }
    Ok((request, status))
}

pub(super) async fn request_for_browser_cookie_with_receipt(
    auth: &AuthState,
    owner: &SubjectId,
    state: &SubjectAuthState,
    budget: VerificationBudget,
    usage: BearerUse,
    receipt: &mut Option<BrowserVerification>,
) -> Result<Option<RequestAuth>, CustodyError> {
    verify_cookie(auth, owner, state, budget, usage, receipt, &mut None).await
}

// formal: blocked — Check the owner and live credential before provider verification and delegation. | async, HTTP | Decided by access_renewal::verification_step and access_browser::browser_step. | auth::person_access::tests::press_tests::only_a_signed_submission_repairs_its_refused_sign_in_during_admission
async fn verify_cookie(
    auth: &AuthState,
    owner: &SubjectId,
    state: &SubjectAuthState,
    budget: VerificationBudget,
    usage: BearerUse,
    receipt: &mut Option<BrowserVerification>,
    status: &mut Option<u16>,
) -> Result<Option<RequestAuth>, CustodyError> {
    let open = |usable| {
        verification_step(VerificationPoint::Open {
            owner: &state.subject == owner,
            usable,
        })
    };
    if open(None) != VerificationStep::CheckToken {
        return Err(unavailable().into());
    }
    let tokens = state.usable_tokens(SystemTime::now());
    let step = open(Some(tokens.is_some()));
    let Some(tokens) = tokens.filter(|_| step == VerificationStep::Verify) else {
        return Ok(Some(RequestAuth {
            binding: None,
            credential_source: layer2_core::resource_access::CredentialSource::Retained,
            subject: state.subject.clone(),
            authorization: Authorization::none(),
            profile: state.profile.clone(),
            delegated_credential: None,
            asserted_person: false,
            approval_origin: layer2_core::sandbox::agent_io::ApprovalOrigin::Person,
        }));
    };
    let ordinary =
        super::oauth_commands::ordinary_browser_token(auth, tokens.access_token.expose());
    let lookup = verification_step(VerificationPoint::Lookup {
        read: usage == BearerUse::Read,
        poll: usage == BearerUse::Poll,
        ordinary,
    });
    let need_profile = lookup == VerificationStep::Profile;
    let key = VerificationKey::for_request(state, tokens, need_profile);
    let polling = &auth.cookie_verifications.polling;
    let read_key = VerificationKey::for_request(state, tokens, false);
    let cached = if lookup == VerificationStep::Poll {
        polling.get(auth, &read_key)
    } else {
        None
    };
    let started = tokio::time::Instant::now();
    let (verified, source) = if let Some(verified) = cached {
        (Ok(verified), "local_read")
    } else {
        let flight = auth.cookie_verifications.acquire(&key).await;
        let (verified, source) = flight
            .resolve(auth, budget, usage, need_profile, |window| {
                super::identity_retry::verify_detailed_with_profile(
                    auth,
                    None,
                    tokens.access_token.expose(),
                    Some(tokens.expires_at),
                    Some(owner.as_str()),
                    window,
                    need_profile,
                )
            })
            .await;
        if flight.initialized() {
            auth.cookie_verifications.release(&key, &flight).await;
        }
        (verified, source)
    };
    metrics::counter!("cma_cookie_identity_resolutions_total", "source" => source).increment(1);
    tracing::debug!(parent: None, event = "cookie_identity_resolution", source, count = 1u64,
        "Cookie identity verification resolved");
    let verified = match verified.inspect_err(|failure| {
        polling.forget(&read_key);
        failure.record_local_cause();
        identity::verification_failure("cookie_evidence", failure.reason(), failure.status());
    }) {
        Ok(verified) => verified,
        Err(failure) => {
            let refusal = match &failure.error {
                ProviderVerificationError::Rejected(refusal) => Some(refusal),
                _ => None,
            };
            match verification_step(VerificationPoint::Failure {
                publication: failure.cause == VerificationCause::PublicationEpochChanged,
                rejected: refusal.is_some(),
                transient: matches!(failure.error, ProviderVerificationError::Transient(_)),
                limited: matches!(failure.error, ProviderVerificationError::RateLimited(_)),
                incomplete: matches!(failure.error, ProviderVerificationError::Incomplete { .. }),
            }) {
                VerificationStep::PublicationChanged => {
                    return Err(CustodyError::PublicationChanged)
                }
                VerificationStep::Rejected => {
                    *status = refusal.and_then(|value| value.status);
                    return Ok(None);
                }
                VerificationStep::Retry => {
                    failure.error.record_unavailable();
                    return Err(super::identity_retry::unavailable().into());
                }
                _ => {
                    failure.error.record_unavailable();
                    return Err(unavailable().into());
                }
            }
        }
    };
    let permissions = match &verified.permissions {
        PermissionEvidence::Active(permissions) => Some(permissions),
        PermissionEvidence::Inactive => None,
    };
    let step = verification_step(VerificationPoint::Evidence {
        owner: &verified.subject == owner,
        active: permissions.is_some(),
        ordinary,
        led: source == "led",
    });
    if let VerificationStep::Delegate { remember: true }
    | VerificationStep::Inactive { remember: true } = step
    {
        polling.remember(auth, read_key, started, &verified);
    }
    let (authorization, delegated_credential) = match step {
        VerificationStep::Delegate { .. } => (
            crate::permissions::capabilities_from_permissions(
                permissions.ok_or_else(unavailable)?.iter().cloned(),
            ),
            Some(tokens.access_token.expose().to_owned()),
        ),
        VerificationStep::Inactive { .. } => (Authorization::none(), None),
        _ => {
            auth.identity_store
                .invalidate_token(tokens.access_token.expose());
            return Err(unavailable().into());
        }
    };
    *receipt = Some(BrowserVerification {
        key,
        evidence: verified.clone(),
    });
    Ok(Some(RequestAuth {
        binding: None,
        credential_source: layer2_core::resource_access::CredentialSource::Retained,
        subject: verified.subject.clone(),
        authorization,
        profile: verified.profile.clone(),
        delegated_credential,
        asserted_person: false,
        approval_origin: layer2_core::sandbox::agent_io::ApprovalOrigin::Person,
    }))
}

/// Recheck the exact selected credential after any subsequent authorization IO.
/// An unchanged sign-in alone is insufficient: replacement or removal of the
/// verified access token must also invalidate evidence obtained using it.
pub(super) async fn require_current_custody(
    auth: &AuthState,
    state: &SubjectAuthState,
) -> Result<(), StoreError> {
    current_custody(auth, state)
        .await
        .map_err(CustodyError::into_store)
}

pub(super) enum CustodyError {
    Changed,
    PublicationChanged,
    ConsumptionChanged,
    Store(StoreError),
}

impl CustodyError {
    pub(super) fn into_store(self) -> StoreError {
        match self {
            Self::Changed => unavailable(),
            Self::PublicationChanged | Self::ConsumptionChanged => {
                use layer2_core::dependency_diagnostics::{Dependency, Failure, Reason};
                // A browser can recover a changed epoch before reaching this final refusal.
                Failure::new(Dependency::Local, Reason::AuthorityChanged).record();
                unavailable()
            }
            Self::Store(error) => error,
        }
    }
}

impl From<StoreError> for CustodyError {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

/// Keep confirmed credential changes distinct from an unreadable auth store.
pub(super) async fn current_custody(
    auth: &AuthState,
    state: &SubjectAuthState,
) -> Result<(), CustodyError> {
    let tokens = state.tokens.as_ref().ok_or(CustodyError::Changed)?;
    let current = auth
        .store
        .subject(&state.subject)
        .await
        .map_err(CustodyError::Store)?
        .ok_or(CustodyError::Changed)?;
    require_matching_custody(state, tokens, &current, false)
}

pub(super) fn require_matching_custody(
    state: &SubjectAuthState,
    tokens: &DurableSubjectTokens,
    current: &SubjectAuthState,
    exact_expiry: bool,
) -> Result<(), CustodyError> {
    let unchanged = current.subject == state.subject
        && current.incarnation == state.incarnation
        && current.token_generation == state.token_generation
        && current.tokens.as_ref().is_some_and(|current_tokens| {
            current_tokens.access_token == tokens.access_token
                && current_tokens.expires_at > SystemTime::now()
                && (!exact_expiry || current_tokens.expires_at == tokens.expires_at)
        });
    if !unchanged {
        identity::verification_failure("cookie", "authority_changed", None);
        return Err(CustodyError::Changed);
    }
    Ok(())
}

pub(super) fn check_evidence_lifetime(
    auth: &AuthState,
    evidence: &identity::VerifiedSubject,
) -> Result<(), CustodyError> {
    if let Some(cause) = super::identity_lifetime::failure(auth, evidence) {
        let error = ProviderVerificationError::Unavailable(
            "cookie identity evidence expired or changed".into(),
        );
        let failure = VerificationFailure::new(error, cause);
        identity::verification_failure("cookie_evidence", failure.reason(), failure.status());
        return Err(if cause == VerificationCause::ConsumptionEpochChanged {
            CustodyError::ConsumptionChanged
        } else {
            unavailable().into()
        });
    }
    Ok(())
}

fn unavailable() -> StoreError {
    StoreError::Unavailable("cookie authorization could not be verified".into())
}
