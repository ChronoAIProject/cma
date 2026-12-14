//! Request-local cookie authority, fenced against concurrent token replacement.

use std::collections::HashMap;
use std::sync::{Arc, Weak};
use std::time::{Duration, SystemTime};

use layer2_core::{Authorization, StoreError, SubjectId};
use tokio::sync::{Mutex, OnceCell};

use super::{
    identity,
    permissions::PermissionEvidence,
    persistence::{DurableSubjectTokens, SecretDigest, SubjectAuthState},
    verification_error::{ProviderVerificationError, VerificationCause, VerificationFailure},
    AuthState, RequestAuth,
};

pub const PROVIDER_VERIFICATION_TIMEOUT: Duration = super::identity_retry::DEADLINE;
pub const MAX_VERIFICATION_FLIGHTS: usize = 256;
pub type VerificationFlight = OnceCell<Result<Arc<identity::VerifiedSubject>, VerificationFailure>>;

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
        let flight = Arc::new(OnceCell::new());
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
    let mut receipt = None;
    let request =
        request_for_browser_cookie_with_receipt(auth, owner, &state, timeout, false, &mut receipt)
            .await
            .map_err(CustodyError::into_store)?;
    if request.is_none() || receipt.is_some() {
        require_current_custody(auth, &state).await?;
    }
    if let Some(receipt) = receipt {
        check_evidence_lifetime(auth, &receipt.evidence).map_err(CustodyError::into_store)?;
        super::identity_lifetime::retain(&receipt.evidence);
    }
    Ok(request)
}

pub(super) async fn request_for_browser_cookie_with_receipt(
    auth: &AuthState,
    owner: &SubjectId,
    state: &SubjectAuthState,
    timeout: Duration,
    ordinary_read: bool,
    receipt: &mut Option<BrowserVerification>,
) -> Result<Option<RequestAuth>, CustodyError> {
    if &state.subject != owner {
        return Err(unavailable().into());
    }
    let Some(tokens) = state.usable_tokens(SystemTime::now()) else {
        return Ok(Some(RequestAuth {
            binding: None,
            credential_source: layer2_core::resource_access::CredentialSource::Retained,
            subject: state.subject.clone(),
            authorization: Authorization::none(),
            profile: state.profile.clone(),
            delegated_credential: None,
        }));
    };
    let need_profile = !ordinary_read
        || !super::oauth_commands::ordinary_browser_token(auth, tokens.access_token.expose());
    let key = VerificationKey::for_request(state, tokens, need_profile);
    let flight = auth.cookie_verifications.acquire(&key).await;
    // The whole retry sequence and its deadline belong to the shared flight.
    // Only callers admitted while it is unfinished can share this exact result.
    let led = std::sync::atomic::AtomicBool::new(false);
    let verified = match tokio::time::timeout(
        timeout,
        flight.get_or_init(|| {
            led.store(true, std::sync::atomic::Ordering::Relaxed);
            super::identity_retry::verify_detailed_with_profile(
                auth,
                None,
                tokens.access_token.expose(),
                Some(tokens.expires_at),
                Some(owner.as_str()),
                timeout,
                need_profile,
            )
        }),
    )
    .await
    {
        Ok(result) => result.clone(),
        Err(_) => {
            let error =
                ProviderVerificationError::Unavailable("identity caller deadline elapsed".into());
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
    metrics::counter!("cma_cookie_identity_resolutions_total", "source" => source).increment(1);
    super::identity_observations::resolution(source);
    tracing::debug!(parent: None, event = "cookie_identity_resolution", source, count = 1u64,
        "Cookie identity verification resolved");
    if flight.initialized() {
        auth.cookie_verifications.release(&key, &flight).await;
    }
    let verified = match verified.inspect_err(|failure| {
        failure.record_local_cause();
        identity::verification_failure("cookie_evidence", failure.reason(), failure.status());
    }) {
        Err(failure) if failure.cause == VerificationCause::PublicationEpochChanged => {
            return Err(CustodyError::PublicationChanged);
        }
        Ok(verified) => verified,
        Err(failure) => match failure.error {
            ProviderVerificationError::Rejected(_) => return Ok(None),
            error @ (ProviderVerificationError::RateLimited(_)
            | ProviderVerificationError::Transient(_)
            | ProviderVerificationError::Incomplete { .. }) => {
                error.record_unavailable();
                return Err(super::identity_retry::unavailable().into());
            }
            error @ ProviderVerificationError::Unavailable(_) => {
                error.record_unavailable();
                return Err(unavailable().into());
            }
        },
    };
    if &verified.subject != owner {
        auth.identity_store
            .invalidate_token(tokens.access_token.expose());
        return Err(unavailable().into());
    }

    let (authorization, delegated_credential) = match &verified.permissions {
        PermissionEvidence::Active(permissions) => (
            crate::permissions::capabilities_from_permissions(permissions.iter().cloned()),
            Some(tokens.access_token.expose().to_owned()),
        ),
        PermissionEvidence::Inactive => (Authorization::none(), None),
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
