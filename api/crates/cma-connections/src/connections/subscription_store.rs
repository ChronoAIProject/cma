use std::{borrow::Borrow, time::SystemTime};

use layer2_core::SubjectId;
use layer3_adapter::ingress_budget::{
    AdmittedError, AdmittedOperation, IngressOwnershipPolicy, SharedOwned,
};

use cma_auth::SecretValue;

pub use super::native_codex::DeviceLogin;
use super::SubscriptionError;

#[path = "subscription_store_ingress.rs"]
mod ingress;

/// Domain failures remain distinct from capacity and source-capability failures.
pub type SubscriptionOperation<'a, T> = AdmittedOperation<'a, Result<T, SubscriptionError>>;

pub type SubscriptionRecord =
    crate::rules::SubscriptionRecord<SubjectId, String, SecretValue, PendingLogin, RefreshLease>;

pub type PendingLogin = crate::rules::PendingLogin<
    String,
    DeviceLogin,
    SystemTime,
    String,
    layer2_core::trigger_domain::BrokerHandoffState,
>;

#[derive(Debug, Clone)]
pub struct RefreshLease {
    pub holder: String,
    pub expires_at: SystemTime,
}

// formal: blocked — Rust overflow checks may trap before wrapped_subscription_revision supplies the returned value. candidate_revision and subscription_revision route only the maximum revision to this fallback. | saturated_subscription_revision_matches_the_compiler_overflow_policy
pub(super) fn overflow_subscription_revision(revision: u64) -> u64 {
    // Retain the build's primitive overflow check before returning the wrapped value.
    let _ = revision + 1;
    crate::rules::wrapped_subscription_revision(revision)
}

// formal: core — Borrow the owner from the original record, compare the requested owner and return the exact payload or refusal. | rules::select_subscription_record
pub(super) fn checked_subscription_record<T, E>(
    read: Result<Option<T>, E>,
    owner: &SubjectId,
) -> Result<T, E>
where
    T: Borrow<SubscriptionRecord>,
    E: From<SubscriptionError>,
{
    use crate::rules::{self, SubscriptionReadRefusal};

    let observed = read
        .as_ref()
        .ok()
        .and_then(Option::as_ref)
        .map(|record| record.borrow().owner.as_str());
    let owner_matches = rules::subscription_record_owner(owner.as_str(), observed);
    rules::select_subscription_record(read, owner_matches).map_err(|error| match error {
        SubscriptionReadRefusal::Store(error) => error,
        SubscriptionReadRefusal::SignInRequired => SubscriptionError::SignInRequired.into(),
    })
}

impl SubscriptionRecord {
    // formal: no decision — Construct a fresh owner record with revision one and no credentials, lease or login.
    pub fn empty(owner: SubjectId) -> Self {
        Self {
            owner,
            incarnation: uuid::Uuid::new_v4().to_string(),
            revision: 1,
            cache: None,
            pending: None,
            refresh_lease: None,
        }
    }

    // formal: blocked — The stored PendingLogin contains SystemTime and the domain handoff state. Project its untouched reference and intent to the checked replay selector. | subscription_status_and_cancel_keep_terminal_and_foreign_intents
    pub(super) fn replay(&self, intent: &str) -> Option<&PendingLogin> {
        crate::rules::login_replay(
            self.pending
                .as_ref()
                .map(|login| (login.intent.as_str(), login)),
            intent,
        )
    }
}

#[async_trait::async_trait]
pub trait SubscriptionStore: Send + Sync {
    /// Implementations admit query, decode and retained storage before allocation.
    /// Both the operation and returned record must belong to the input policy.
    // formal: no decision — The trait default always refuses unsupported admitted reads.
    fn get_admitted<'a>(
        &'a self,
        _owner: &'a SharedOwned<SubjectId>,
        _policy: &IngressOwnershipPolicy,
    ) -> Result<SubscriptionOperation<'a, Option<SharedOwned<SubscriptionRecord>>>, AdmittedError>
    {
        Err(AdmittedError::Unsupported("admitted subscription read"))
    }

    /// Expected and next records keep their original custody throughout the CAS.
    /// Admission grants no write authority and does not classify uncertain writes.
    // formal: no decision — The trait default always refuses unsupported admitted writes.
    fn replace_admitted<'a>(
        &'a self,
        _expected: &'a SharedOwned<SubscriptionRecord>,
        _next: &'a SharedOwned<SubscriptionRecord>,
        _policy: &IngressOwnershipPolicy,
    ) -> Result<SubscriptionOperation<'a, bool>, AdmittedError> {
        Err(AdmittedError::Unsupported(
            "admitted subscription replacement",
        ))
    }

    /// Return the record indexed by this owner, if present.
    async fn get(&self, owner: &SubjectId)
        -> Result<Option<SubscriptionRecord>, SubscriptionError>;
    async fn insert(&self, record: SubscriptionRecord) -> Result<bool, SubscriptionError>;
    /// A login completion or stale refresher must never replace newer authority.
    async fn replace(
        &self,
        expected: &SubscriptionRecord,
        next: SubscriptionRecord,
    ) -> Result<bool, SubscriptionError>;
}
