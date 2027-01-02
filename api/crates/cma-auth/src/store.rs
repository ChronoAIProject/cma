//! Durable storage interface used by Agent Manager authentication.

use std::{collections::BTreeSet, time::SystemTime};

use layer2_core::{ServiceId, StoreError, SubjectId};
use serde::{Deserialize, Serialize};

use super::{
    access_publication::{publication, Action, Observation},
    actor_links::{ActorLinkRecord, ActorLoginIntent},
    ApiBearerCustody, BrowserLogin, ProxyGrant, SecretDigest, SecretValue, SubjectAuthState,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryIntent {
    pub subject: SubjectId,
    pub issuer: String,
    pub required: BTreeSet<ServiceId>,
    pub requested: BTreeSet<ServiceId>,
    pub redirect_uri: String,
    pub return_to: String,
}

#[derive(Debug, Clone)]
pub struct LoginAttempt {
    pub id: SecretDigest,
    pub browser_binding: SecretDigest,
    pub verifier: SecretValue,
    /// Validated application-relative path restored after sign-in.
    pub return_to: Option<String>,
    /// Server-created authority intent; never inferred from return_to.
    pub actor_link_intent: Option<ActorLoginIntent>,
    pub service_authorization: Option<RecoveryIntent>,
    /// Asked the provider not to interact; a refusal returns to `return_to`.
    pub silent: bool,
    /// A silent-origin attempt has already escalated once to provider consent.
    pub consent_requested: bool,
    /// Absent on predecessor attempts, which are adopted before callback IO.
    pub custody_reserved: bool,
    /// Start of the explicit attempt, retained independently of response delivery.
    pub started_at: Option<SystemTime>,
    pub expires_at: SystemTime,
}

pub use crate::access_publication::SignInSubject;

// formal: core — Only an attempted write has a definite negative result without a fence. | access_publication::publication
fn unsupported_access<T>(refusal: Option<T>) -> Result<T, StoreError> {
    let step = publication(Observation::Unsupported {
        writing: refusal.is_some(),
    });
    match (step, refusal) {
        (Action::Refuse, Some(value)) => Ok(value),
        _ => Err(StoreError::Unavailable(
            "access admission unavailable".into(),
        )),
    }
}

#[async_trait::async_trait]
pub trait AuthStore: Send + Sync {
    /// Return the shared mark before an exchange, or no mark during deletion.
    // formal: core — An unsupported admission has no trustworthy mark. | access_publication::publication
    async fn access_mark(&self, _owner: &SubjectId) -> Result<Option<String>, StoreError> {
        unsupported_access(None)
    }

    /// Publish under the original mark and the original subject condition in one transaction.
    // formal: core — Unsupported publication is a definite refusal. | access_publication::publication
    async fn publish_fetched_access(
        &self,
        _mark: &str,
        _previous: SignInSubject<'_>,
        _state: SubjectAuthState,
    ) -> Result<bool, StoreError> {
        unsupported_access(Some(false))
    }

    /// Advance discovery for this owner's credential waits once access is durable.
    // formal: no decision — Adapters without a discovery queue rely on ordinary retries.
    fn wake_waiting_creations(&self, _owner: &SubjectId) {}

    /// A poll is eligible only for the owner's matching waiting creation.
    // formal: core — Absence of a lifecycle reader supplies no waiting evidence. | access_request::request_step
    async fn waiting_for_access(&self, _owner: &SubjectId, _id: &str) -> Result<bool, StoreError> {
        use crate::access_request::{request_step, RequestEvent, RequestStep};
        Ok(request_step(RequestEvent::Waiting(None)) == RequestStep::ReadMark)
    }

    async fn store_sign_in_with_retirement_wake(
        &self,
        _previous: SignInSubject<'_>,
        _state: SubjectAuthState,
    ) -> Result<bool, StoreError> {
        Err(StoreError::Unavailable(
            "retirement wake admission is unavailable".into(),
        ))
    }

    /// A successful take durably schedules recovery before the caller may redeem the code.
    async fn take_service_authorization_with_retirement_wake(
        &self,
        _id: &SecretDigest,
        _binding: &SecretDigest,
    ) -> Result<Option<LoginAttempt>, StoreError> {
        Err(StoreError::Unavailable(
            "retirement wake admission is unavailable".into(),
        ))
    }

    async fn insert_proxy_grant(&self, _grant: ProxyGrant) -> Result<bool, StoreError> {
        Err(StoreError::Unavailable(
            "identity proxy grants are not configured".into(),
        ))
    }
    async fn proxy_grant(&self, _id: &[u8; 32]) -> Result<Option<ProxyGrant>, StoreError> {
        Err(StoreError::Unavailable(
            "identity proxy grants are not configured".into(),
        ))
    }
    async fn due_actor_wakeups(
        &self,
        _due_before: u64,
        _limit: usize,
    ) -> Result<Vec<ActorLinkRecord>, StoreError> {
        Err(StoreError::Unavailable(
            "actor wakeups are not configured".into(),
        ))
    }
    async fn due_actor_links(
        &self,
        _renewed_before: u64,
        _after_actor_key: Option<&str>,
        _limit: usize,
    ) -> Result<Vec<ActorLinkRecord>, StoreError> {
        Err(StoreError::Unavailable(
            "actor links are not configured".into(),
        ))
    }
    async fn actor_link_for_actor(
        &self,
        _actor_key: &str,
    ) -> Result<Option<ActorLinkRecord>, StoreError> {
        Err(StoreError::Unavailable(
            "actor links are not configured".into(),
        ))
    }
    async fn actor_link_by_id(
        &self,
        _link_id: &str,
    ) -> Result<Option<ActorLinkRecord>, StoreError> {
        Err(StoreError::Unavailable(
            "actor links are not configured".into(),
        ))
    }
    async fn replace_actor_link(
        &self,
        _expected_revision: Option<u64>,
        _link: ActorLinkRecord,
    ) -> Result<bool, StoreError> {
        Err(StoreError::Unavailable(
            "actor links are not configured".into(),
        ))
    }
    /// Immutable, independently held API credential; never replaces a login.
    async fn insert_api_bearer(&self, custody: ApiBearerCustody) -> Result<bool, StoreError>;
    async fn api_bearer(&self, id: &SecretDigest) -> Result<Option<ApiBearerCustody>, StoreError>;
    async fn put_login_attempt(&self, attempt: LoginAttempt) -> Result<(), StoreError>;
    async fn take_login_attempt(
        &self,
        id: &SecretDigest,
        browser_binding: &SecretDigest,
    ) -> Result<Option<LoginAttempt>, StoreError>;
    /// Reserve custody before the initiating-browser cookie is delivered. No authority yet.
    async fn reserve_browser_login(
        &self,
        _id: SecretDigest,
        _expires_at: SystemTime,
    ) -> Result<bool, StoreError> {
        Err(StoreError::Unavailable(
            "browser login reservation is not configured".into(),
        ))
    }
    /// Atomically promote an unexpired reservation; never recreate one removed by logout.
    async fn complete_browser_login(
        &self,
        _binding: &SecretDigest,
        _login: BrowserLogin,
        _explicit_started_at: Option<SystemTime>,
    ) -> Result<bool, StoreError> {
        Err(StoreError::Unavailable(
            "browser login fencing is not configured".into(),
        ))
    }
    async fn renew_browser_login(
        &self,
        _binding: &SecretDigest,
        _expires_at: SystemTime,
    ) -> Result<bool, StoreError> {
        Err(StoreError::Unavailable(
            "browser login renewal is not configured".into(),
        ))
    }
    async fn revoke_browser_binding(&self, id: &SecretDigest) -> Result<(), StoreError> {
        self.delete_browser_login(id).await
    }
    async fn browser_sign_in_preference(
        &self,
        _binding: &SecretDigest,
        _started_at: SystemTime,
    ) -> Result<bool, StoreError> {
        Ok(false)
    }
    async fn logout_browser_custody(
        &self,
        id: &SecretDigest,
        binding_cookie: bool,
        _suppress_preference: bool,
    ) -> Result<(), StoreError> {
        if binding_cookie {
            self.revoke_browser_binding(id).await
        } else {
            self.delete_browser_login(id).await
        }
    }
    #[cfg(any(test, feature = "test-support"))]
    async fn put_browser_login(&self, _login: BrowserLogin) -> Result<(), StoreError> {
        Err(StoreError::Unavailable(
            "browser login fixture is unavailable".into(),
        ))
    }
    async fn browser_login(&self, id: &SecretDigest) -> Result<Option<BrowserLogin>, StoreError>;
    /// Read browser custody and its subject in one store operation. Expired logins
    /// need no subject decoding: the caller must revoke them before authorizing.
    async fn browser_session(
        &self,
        id: &SecretDigest,
    ) -> Result<Option<(BrowserLogin, Option<SubjectAuthState>)>, StoreError>;
    async fn delete_browser_login(&self, id: &SecretDigest) -> Result<(), StoreError>;
    /// Read only the selected owner's binding, independently of unrelated profile fields.
    // formal: blocked — Select the receipt owner before reading and checking that owner's pair. | async, subject store | Decided by access_publication::publication. | auth::person_access::tests::publication_tests::erasure_selects_an_owner_before_reading_the_pair
    async fn erasure_binding(
        &self,
        deletion: &layer2_core::account_deletion::AccountDeletion,
    ) -> Result<Option<crate::AccessHandle>, StoreError> {
        let step = publication(Observation::Receipt {
            owner: deletion.subject.is_some(),
            lease: None,
        });
        let (Action::ReadDecoded, Some(owner)) = (step, deletion.subject.as_ref()) else {
            return Err(StoreError::Unavailable("missing erasure owner".into()));
        };
        let row = self.subject(owner).await?;
        let handle = row.as_ref().is_some_and(|row| row.access_handle.is_some());
        let choice = publication(Observation::Selection {
            rows: Some(usize::from(row.is_some())),
            owner: owner.as_str(),
            stored: row.as_ref().map(|row| Some(row.subject.as_str())),
            id: handle,
            key: handle,
        });
        match (choice, row.and_then(|row| row.access_handle)) {
            (Action::Done, None) => Ok(None),
            (Action::Open, Some(pair)) => Ok(Some(pair)),
            _ => Err(StoreError::Unavailable(
                "cannot confirm binding owner".into(),
            )),
        }
    }

    async fn insert_subject(&self, state: SubjectAuthState) -> Result<bool, StoreError>;
    /// Successful login alone may replace an exact unfenced current-schema row.
    async fn replace_unfenced_subject(&self, state: SubjectAuthState) -> Result<bool, StoreError>;
    async fn replace_subject(
        &self,
        expected_incarnation: &str,
        expected_revision: u64,
        state: SubjectAuthState,
    ) -> Result<bool, StoreError>;
    async fn subject(&self, subject: &SubjectId) -> Result<Option<SubjectAuthState>, StoreError>;
}
