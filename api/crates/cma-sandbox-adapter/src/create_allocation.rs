//! Durable authority for the original provider allocation of a numbered Create.
use std::{future::Future, sync::Arc};

use cma_sandbox_contract::create_allocation as contract;

use crate::agent_sandbox::native::{NativePoolClaim, NativePoolClaimRequest, NativePoolCleanup};
use crate::{
    create_allocation_rules::create_finality_identity_matches, provider::rollback_authority_fields,
};
use cma_sandbox_contract::error::{AdapterError, Result};

pub use contract::{
    AllocationObject, AllocationPost, AllocationResource, AllocationSend, CreateAllocation,
};

pub type CreateAllocationClaim =
    contract::CreateAllocationClaim<NativePoolClaimRequest, NativePoolClaim>;
pub type CreateAllocationRollback = contract::CreateAllocationRollback<CreateAllocationClaim>;
pub type RecordedAllocationPost = contract::RecordedAllocationPost<NativePoolCleanup>;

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
    // formal: no decision — Construct the fixture-only original absent finality with the supplied rollback.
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
    // formal: no decision — Project the supplied cleanup Claim and retain the exact cleanup and rollback.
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
    // formal: core — Match every original rollback field, including optional runtime and complete typed Claim authority. | create_allocation_rules::create_finality_identity_matches
    pub fn matches(&self, rollback: &CreateAllocationRollback) -> bool {
        create_finality_identity_matches(
            &rollback_authority_fields(&self.rollback),
            &rollback_authority_fields(rollback),
        )
    }

    // formal: no decision — Borrow the original controller observation.
    pub fn controller(&self) -> Option<&AllocationObject> {
        self.controller.as_ref()
    }

    // formal: no decision — Borrow the original Claim observation.
    pub fn claim(&self) -> Option<&AllocationObject> {
        self.claim.as_ref()
    }

    // formal: no decision — Borrow the complete optional Claim inventory version.
    pub fn claim_list_version(&self) -> Option<&str> {
        self.claim_list_version.as_deref()
    }

    // formal: no decision — Borrow both original optional inventory versions.
    pub fn claim_compute_inventory(&self) -> Option<(&str, &str)> {
        self.claim_compute_inventory
            .as_ref()
            .map(|(controllers, pods)| (controllers.as_str(), pods.as_str()))
    }

    // formal: no decision — Borrow the exact original Claim cleanup plan.
    pub fn claim_cleanup(&self) -> Option<&NativePoolCleanup> {
        self.claim_cleanup.as_ref()
    }

    // formal: no decision — Borrow the original controller and Pod inventory versions.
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

    // formal: no decision — Return the preserved default false checkpoint acknowledgement.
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

    /// Close the single admitted POST after a definitive refusal or proof that
    /// it was never sent. Rollback still verifies the provider inventory.
    async fn refuse_post(&self, post: &AllocationPost) -> Result<()>;
}

pub(crate) struct AllocationDispatch {
    allocation: CreateAllocation,
    pub(crate) journal: Arc<dyn AllocationDispatchJournal>,
}

impl AllocationDispatch {
    // formal: core — Match the requested Sandbox and generation before handing out the retained allocation. | cma_sandbox_contract::create_allocation::create_dispatch_matches
    pub(crate) fn allocation(
        &self,
        sandbox_id: &str,
        runtime_generation: u64,
    ) -> Result<CreateAllocation> {
        if !contract::create_dispatch_matches(
            &self.allocation.sandbox_id,
            self.allocation.runtime_generation,
            sandbox_id,
            runtime_generation,
        ) {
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

// formal: blocked — Scope the original admitted allocation and its journal only while the supplied effect runs. | Tokio task-local storage and original effect future | Preserve the same allocation, journal, nested-scope restoration and effect result. | create_allocation::tests::dispatch_scope_is_visible_only_while_the_original_effect_runs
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

/// Observe whether this task is executing under an admitted Create dispatch.
// formal: blocked — Observe the current task's original scope. | Tokio task-local storage | Inside the scope the dispatch is present; outside it and after it returns the dispatch is absent. | create_allocation::tests::dispatch_scope_is_visible_only_while_the_original_effect_runs
pub fn create_dispatch_active() -> bool {
    ALLOCATION_DISPATCH.try_with(|_| ()).is_ok()
}

#[cfg(test)]
mod tests;
