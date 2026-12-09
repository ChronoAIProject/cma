//! Durable authority for the original provider allocation of a numbered Create.
use std::{future::Future, sync::Arc};

use serde::{Deserialize, Serialize};

use crate::agent_sandbox::{NativePoolClaim, NativePoolClaimRequest, NativePoolCleanup};
use crate::{AdapterError, HomeVolumeScope, Result, RuntimeHandle};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateAllocation {
    pub sandbox_id: String,
    pub allocation_id: String,
    pub operation_id: String,
    pub originating_fence: u64,
    pub runtime_generation: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AllocationResource {
    Sandbox,
    Claim,
}

/// The immutable record of one provider POST, persisted before the request is sent.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AllocationPost {
    pub allocation: CreateAllocation,
    pub scope: HomeVolumeScope,
    pub namespace: String,
    pub resource: AllocationResource,
    pub name: String,
    pub request_digest: String,
}

impl AllocationPost {
    pub(crate) fn marker(&self) -> Result<String> {
        crate::provider_request_digest(self)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AllocationObject {
    pub uid: String,
    pub resource_version: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AllocationSend {
    /// This invocation alone acquired permission to issue the POST.
    Send,
    /// A prior invocation may have sent the request. Only observation is allowed.
    Observe(Option<AllocationObject>),
    Refused,
    Closed,
}

/// Current rollback custody. The original allocation identity survives takeover.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CreateAllocationRollback {
    pub allocation: CreateAllocation,
    pub owner_member: String,
    pub owner_epoch: u64,
    pub write_fence: u64,
    pub action_key: String,
    pub original_runtime: Option<RuntimeHandle>,
    pub native_claim: Option<Box<CreateAllocationClaim>>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CreateAllocationClaim {
    pub request: NativePoolClaimRequest,
    pub recorded: Option<NativePoolClaim>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecordedAllocationPost {
    pub post: AllocationPost,
    pub object: Option<AllocationObject>,
    pub claim_cleanup: Option<NativePoolCleanup>,
    pub refused: bool,
}

/// Provider observations made after all sends for this allocation have settled.
#[derive(Debug)]
pub struct CreateAllocationFinality {
    pub(crate) rollback: CreateAllocationRollback,
    pub(crate) controller: Option<AllocationObject>,
    pub(crate) claim: Option<AllocationObject>,
    pub(crate) claim_list_version: Option<String>,
    pub(crate) claim_compute_inventory: Option<(String, String)>,
    pub(crate) claim_cleanup: Option<NativePoolCleanup>,
    pub(crate) controller_list_version: String,
    pub(crate) pod_list_version: String,
}

#[cfg(feature = "test-support")]
impl CreateAllocationFinality {
    /// A deterministic fixture provider's observation that nothing of this
    /// exact allocation survives: no controller, Claim or Pod remains.
    pub fn fixture_absent(rollback: CreateAllocationRollback) -> Self {
        Self {
            rollback,
            controller: None,
            claim: None,
            claim_list_version: None,
            claim_compute_inventory: None,
            claim_cleanup: None,
            controller_list_version: "fixture".into(),
            pod_list_version: "fixture".into(),
        }
    }
}

#[cfg(feature = "test-support")]
impl CreateAllocationFinality {
    /// A deterministic fixture provider's proof that the checkpointed Claim,
    /// its members and every owned Pod are gone for this exact rollback.
    pub fn fixture_claim_absent(
        rollback: CreateAllocationRollback,
        cleanup: NativePoolCleanup,
    ) -> Self {
        let claim = cleanup.claim.as_ref().map(|claim| AllocationObject {
            uid: claim.uid.clone(),
            resource_version: claim.resource_version.clone(),
        });
        Self {
            rollback,
            controller: None,
            claim,
            claim_list_version: Some("fixture".into()),
            claim_compute_inventory: None,
            claim_cleanup: Some(cleanup),
            controller_list_version: "fixture".into(),
            pod_list_version: "fixture".into(),
        }
    }
}

impl CreateAllocationFinality {
    pub fn matches(&self, rollback: &CreateAllocationRollback) -> bool {
        self.rollback == *rollback
    }

    pub fn controller(&self) -> Option<&AllocationObject> {
        self.controller.as_ref()
    }

    pub fn claim(&self) -> Option<&AllocationObject> {
        self.claim.as_ref()
    }

    pub fn claim_list_version(&self) -> Option<&str> {
        self.claim_list_version.as_deref()
    }

    pub fn claim_compute_inventory(&self) -> Option<(&str, &str)> {
        let (controllers, pods) = self.claim_compute_inventory.as_ref()?;
        Some((controllers, pods))
    }

    pub fn claim_cleanup(&self) -> Option<&NativePoolCleanup> {
        self.claim_cleanup.as_ref()
    }

    pub fn inventory_versions(&self) -> (&str, &str) {
        (&self.controller_list_version, &self.pod_list_version)
    }
}

#[async_trait::async_trait]
pub trait AllocationRollbackJournal: AllocationDispatchJournal {
    /// Read the recorded send only under exact current rollback authority.
    /// Absence of a send record cannot prove that an older provider did not send.
    async fn fenced_post(
        &self,
        rollback: &CreateAllocationRollback,
        resource: AllocationResource,
    ) -> Result<Option<RecordedAllocationPost>>;

    async fn checkpoint_claim_cleanup(
        &self,
        _rollback: &CreateAllocationRollback,
        _post: &RecordedAllocationPost,
        _cleanup: &NativePoolCleanup,
    ) -> Result<bool> {
        Ok(false)
    }
}

/// Durable custody of a prepared Create's original native Claim cleanup.
/// The checkpoint lives under the original operation; the cold POST journal
/// is not involved because a prepared Claim was posted by its preparer.
#[async_trait::async_trait]
pub trait PreparedClaimRollbackJournal: Send + Sync {
    /// The checkpoint recorded under the still-current Phase R authority and
    /// placement. Lost custody is `Unavailable`, never an empty checkpoint.
    async fn prepared_cleanup(
        &self,
        rollback: &CreateAllocationRollback,
    ) -> Result<Option<NativePoolCleanup>>;

    /// Replace exactly `prior` with `next` under current Phase R custody,
    /// before any provider deletion depends on it.
    async fn checkpoint_prepared_cleanup(
        &self,
        rollback: &CreateAllocationRollback,
        prior: Option<&NativePoolCleanup>,
        next: &NativePoolCleanup,
    ) -> Result<()>;
}

#[async_trait::async_trait]
pub trait AllocationDispatchJournal: Send + Sync {
    /// Serialize send authorization with closure under the current Create lease.
    async fn begin_post(&self, post: &AllocationPost) -> Result<AllocationSend>;

    /// Record an exact authenticated response or readback of the original POST.
    /// This may settle a pending send after rollback has closed authorization.
    async fn observe_post(&self, post: &AllocationPost, object: &AllocationObject) -> Result<()>;

    /// Record a definitive provider refusal of the single admitted POST.
    async fn refuse_post(&self, post: &AllocationPost) -> Result<()>;
}

pub(crate) struct AllocationDispatch {
    allocation: CreateAllocation,
    pub(crate) journal: Arc<dyn AllocationDispatchJournal>,
}

impl AllocationDispatch {
    pub(crate) fn allocation(
        &self,
        sandbox_id: &str,
        runtime_generation: u64,
    ) -> Result<CreateAllocation> {
        if self.allocation.sandbox_id != sandbox_id
            || self.allocation.runtime_generation != runtime_generation
        {
            return Err(AdapterError::Rejected(
                "provider POST belongs to another Create allocation".into(),
            ));
        }
        Ok(self.allocation.clone())
    }
}

tokio::task_local! {
    pub(crate) static ALLOCATION_DISPATCH: Arc<AllocationDispatch>;
}

pub async fn with_allocation_dispatch<T>(
    allocation: CreateAllocation,
    journal: Arc<dyn AllocationDispatchJournal>,
    effect: impl Future<Output = T>,
) -> T {
    ALLOCATION_DISPATCH
        .scope(
            Arc::new(AllocationDispatch {
                allocation,
                journal,
            }),
            effect,
        )
        .await
}
