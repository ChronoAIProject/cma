use super::NativePoolSpecValidation;
use cma_sandbox_adapter::native_claims::{
    self, ClaimBinding, NativeClaimError, ObservedClaim, RetainedClaim,
};
use cma_sandbox_adapter::native_claims_policy::{native_claim_journal, NativeClaimJournal};
use kube::api::DynamicObject;

use super::super::allocation_dispatch;
use super::create_rollback::ClaimRollbackGuard;
use super::{
    api_error, create_observed, model, rejected, unavailable, AgentSandboxPools, NativePoolClaim,
    NativePoolClaimRequest, Result,
};
use crate::create_allocation::{AllocationResource, ALLOCATION_DISPATCH};

impl AgentSandboxPools {
    // formal: blocked — Await absence for the exact retained Claim. | Adapter named GET and monotonic polling | Forward the original name and UID and preserve the provider refusal class. | agent_sandbox::pool::native_home_tests::retirement_finality_tests::verified_retirement_retries_lost_deletion_without_reconstructing_a_receipt
    pub(crate) async fn wait_claim_absent(&self, original: &NativePoolClaim) -> Result<()> {
        native_claims::wait_claim_absent(&self.claims, &original.name, &original.uid)
            .await
            .map_err(Into::into)
    }

    /// Only call after storing the request. Name derives from logical Sandbox and
    /// generation, so a changed image/pool cannot allocate a second claim on retry.
    // formal: blocked — Use the ordinary typed Claim request. | Adapter Claim provider operation | No numbered allocation key is invented. | agent_sandbox::pool::tests::claim_has_no_cold_overrides_and_pins_receipted_identity_across_retries_and_deletion
    pub async fn claim(&self, request: &NativePoolClaimRequest) -> Result<NativePoolClaim> {
        self.claim_inner(request, None).await
    }

    // formal: blocked — Use the original numbered Claim key. | Adapter Claim provider operation | Forward the admitted key without generating another identity. | native_claims::existing_claim_does_not_wait_for_a_binding
    pub(super) async fn claim_named(
        &self,
        request: &NativePoolClaimRequest,
        allocation_key: &str,
    ) -> Result<NativePoolClaim> {
        self.claim_inner(request, Some(allocation_key)).await
    }

    // formal: blocked — Supply the typed native Claim admission and journal to the provider. | Layer 3 rendering, task-local journal and binding policy | Derive only the deterministic name, require the original key and provider scope for journaling, and preserve ordinary versus numbered dispatch. | native_claims::existing_claim_does_not_wait_for_a_binding
    async fn claim_inner(
        &self,
        request: &NativePoolClaimRequest,
        allocation_key: Option<&str>,
    ) -> Result<NativePoolClaim> {
        let sandbox_id = &request.home.sandbox_id;
        let sandbox_id = match allocation_key {
            Some(key) => super::super::model::allocation_sandbox_id(key, sandbox_id)?,
            None => sandbox_id,
        };
        let desired = model::claim_named(&self.config, request, sandbox_id)?;
        let observed = native_claims::claim_or_create(
            &self.claims,
            &desired,
            ClaimBinding {
                speculate: request.home.policy.is_native_vct(),
                check: self.verify_binding(&request.pool),
                validate_pool: || request.pool.spec.validate(),
            },
            || {
                let (journal, scope) = match native_claim_journal(
                    ALLOCATION_DISPATCH.try_with(std::sync::Arc::clone).ok(),
                    allocation_key,
                    self.create_scope.as_ref(),
                ) {
                    NativeClaimJournal::Ordinary => return Ok(None),
                    NativeClaimJournal::MissingKey => {
                        return Err(rejected("journaled Claim lacks an admitted allocation key"));
                    }
                    NativeClaimJournal::MissingScope => {
                        return Err(rejected("journaled Claim lacks its compute provider scope"));
                    }
                    NativeClaimJournal::Journaled(journal, scope) => (journal, scope),
                };
                let post = allocation_dispatch::recorded_post(
                    &request.home.sandbox_id,
                    request.runtime_generation,
                    scope,
                    AllocationResource::Claim,
                    &desired,
                )?;
                Ok(post.map(|post| (post, journal)))
            },
            |(post, journal), actual| {
                let object = allocation_dispatch::observe(&post, actual);
                async move { journal.journal.observe_post(&post, &object?).await }
            },
            |post| async {
                match post {
                    Some((post, _)) => {
                        allocation_dispatch::create(&self.claims, &desired, post, verify_claim)
                            .await
                    }
                    None => create_observed(&self.claims, &desired).await,
                }
            },
        )
        .await?;
        Ok(typed_receipt(request, observed))
    }

    /// A persisted claim receipt never silently acquires a replacement claim UID.
    // formal: blocked — Return the typed Claim from the exact provider observation. | Adapter named GET and typed Claim receipt | Project the successful receipt and preserve the original refusal. | native_claims::observed_claim_keeps_its_original_identity_and_assignment
    pub async fn observe_claim(&self, original: &NativePoolClaim) -> Result<NativePoolClaim> {
        self.observe_claim_resource(original)
            .await
            .map(|(current, _)| current)
    }

    // formal: blocked — Rebuild provider intent from the typed retained receipt. | Layer 3 typed rendering and Adapter named GET | Supply original name, UID and assignment, then return the same qualified provider object. | native_claims::observed_claim_keeps_its_original_identity_and_assignment
    pub(super) async fn observe_claim_resource(
        &self,
        original: &NativePoolClaim,
    ) -> Result<(NativePoolClaim, DynamicObject)> {
        let desired = model::claim_for_receipt(&self.config, original)?;
        let (observed, actual) =
            native_claims::observe_claim(&self.claims, retained_claim(original), &desired).await?;
        Ok((typed_receipt(&original.request, observed), actual))
    }

    /// Request foreground deletion, then let the lifecycle worker establish both
    /// Claim and original owned Pod absence before releasing the adopted Home.
    // formal: blocked — Request deletion without claiming descendant finality. | Adapter foreground deletion | An absent Claim alone produces no finality receipt. | native_claims::delete_confirms_after_read_and_uses_actual_preconditions
    pub async fn delete_claim(&self, original: &NativePoolClaim) -> Result<()> {
        self.delete_claim_after_confirmation(original, None).await
    }

    // formal: blocked — Bind the typed original Claim and rollback guard to deletion. | Layer 3 typed rendering and rollback journal | The guard future runs only after the exact provider read and before DELETE. | native_claims::delete_confirms_after_read_and_uses_actual_preconditions
    pub(super) async fn delete_claim_after_confirmation(
        &self,
        original: &NativePoolClaim,
        guard: Option<&ClaimRollbackGuard<'_>>,
    ) -> Result<()> {
        let desired = model::claim_for_receipt(&self.config, original)?;
        native_claims::delete_claim(&self.claims, retained_claim(original), &desired, async {
            if let Some(guard) = guard {
                guard.confirm().await?;
            }
            Ok(())
        })
        .await
    }
}

// formal: no decision — Borrow the original typed name, UID and assignment.
fn retained_claim(original: &NativePoolClaim) -> RetainedClaim<'_> {
    RetainedClaim {
        name: &original.name,
        uid: &original.uid,
        assignment: original.sandbox_name.as_deref(),
    }
}

// formal: no decision — Preserve the typed request and carry the observed receipt fields.
fn typed_receipt(request: &NativePoolClaimRequest, observed: ObservedClaim) -> NativePoolClaim {
    NativePoolClaim {
        request: request.clone(),
        name: observed.name,
        uid: observed.uid,
        resource_version: observed.resource_version,
        sandbox_name: observed.assignment,
    }
}

// formal: blocked — Forward exact provider Claim shape and preserve error class. | Adapter Kubernetes resource and override verification | Use the original actual and desired objects. | native_claims::claim_overrides_use_exact_raw_container_shapes
pub(super) fn verify_claim(actual: &DynamicObject, desired: &DynamicObject) -> Result<()> {
    native_claims::verify_claim(actual, desired).map_err(Into::into)
}

// formal: blocked — Attach the original typed request to its provider receipt. | Adapter Kubernetes receipt projection | Pass the same object and preserve its exact field errors. | native_claims::claim_receipt_preserves_assignment_and_error_order
pub(super) fn receipt(
    request: &NativePoolClaimRequest,
    actual: &DynamicObject,
) -> Result<NativePoolClaim> {
    Ok(typed_receipt(
        request,
        native_claims::claim_receipt(actual)?,
    ))
}

impl From<NativeClaimError> for crate::AdapterError {
    // formal: blocked — Preserve the four Claim provider and refusal routes. | Foreign Kubernetes and Adapter errors | Convert provider and shape errors with their existing mappers, and preserve rejected and unavailable details. | agent_sandbox::pool::tests::native_claim_errors_keep_the_existing_adapter_routes
    fn from(error: NativeClaimError) -> Self {
        match error {
            NativeClaimError::Provider(error) => api_error(error),
            NativeClaimError::Shape(error) => model::pool_verification_error(error),
            NativeClaimError::Rejected(detail) => rejected(detail),
            NativeClaimError::Unavailable(detail) => unavailable(detail),
        }
    }
}
