use std::time::SystemTime;

use layer2_core::SubjectId;
use layer3_adapter::ingress_budget::{
    AdmittedError, AdmittedOperation, IngressOwnershipPolicy, SharedOwned,
};

use cma_am_auth::SecretValue;

pub use super::native_codex::DeviceLogin;
use super::SubscriptionError;

#[path = "subscription_store_ingress.rs"]
mod ingress;

/// Domain failures remain distinct from capacity and source-capability failures.
pub type SubscriptionOperation<'a, T> = AdmittedOperation<'a, Result<T, SubscriptionError>>;

#[derive(Debug, Clone)]
pub struct SubscriptionRecord {
    pub owner: SubjectId,
    pub incarnation: String,
    pub revision: u64,
    pub cache: Option<SecretValue>,
    pub pending: Option<PendingLogin>,
    pub refresh_lease: Option<RefreshLease>,
}

#[derive(Debug, Clone)]
pub struct PendingLogin {
    pub intent: String,
    pub device: DeviceLogin,
    pub expires_at: SystemTime,
    pub heartbeat_at: SystemTime,
    pub worker: String,
    pub state: layer2_core::trigger_domain::BrokerHandoffState,
}

#[derive(Debug, Clone)]
pub struct RefreshLease {
    pub holder: String,
    pub expires_at: SystemTime,
}

// formal: open — The checked successor covers representable revisions. Fall back to Rust overflow checking for records outside the Mongo revision bound. | subscription_revision_rule
pub(super) fn next_revision(revision: u64) -> u64 {
    crate::rules::subscription_revision(revision).unwrap_or_else(|| revision + 1)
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
