use cma_sandbox_adapter::hosted_acp_ingress_components::{
    conversation_pool_storage_bytes, covers_conversation_pool_storage,
};

use crate::ingress_budget::{sizing, AdmissionRefusal, AllocationPlan, IngressOwnershipPolicy};

// formal: blocked — Read the actual semaphore layout and construct its allocation plan. | Tokio platform layout and Layer 3 AllocationPlan | Apply conversation_pool_storage_rule to the one layout size returned by the existing sizing function. | conversation_process_storage_charges_and_requires_the_six_pool_layouts
pub(super) fn storage_plan() -> Result<AllocationPlan, AdmissionRefusal> {
    const PHASE: &str = "conversation process pools";
    let pool_bytes = sizing::semaphore_storage_bytes()?;
    let total = conversation_pool_storage_bytes(pool_bytes)
        .ok_or(AdmissionRefusal::InvalidPlan { phase: PHASE })?;
    AllocationPlan::checked(PHASE, &[total])
}

// formal: blocked — Check the actual process storage allowance and retain the exact refusal. | Layer 3 IngressOwnershipPolicy and AdmissionRefusal | Apply conversation_pool_allowance_rule to the original bounds and plan. | conversation_process_storage_charges_and_requires_the_six_pool_layouts
pub(in crate::hosted::acp) fn require(
    policy: &IngressOwnershipPolicy,
) -> Result<(), AdmissionRefusal> {
    let available = policy.bounds().process_storage_bytes();
    let required = storage_plan()?.requested_bytes();
    if !covers_conversation_pool_storage(available, required) {
        return Err(AdmissionRefusal::InvalidPlan {
            phase: "conversation process metadata",
        });
    }
    Ok(())
}
