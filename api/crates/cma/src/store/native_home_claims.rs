//! Check retained Claim identity before a pool retirement scan releases a home.
use layer2_core::sandbox::{SandboxHome, SandboxNativePool};
use layer3_adapter::agent_sandbox::NativePoolClaim;

fn claim_identity_invalid(claim: &NativePoolClaim, native: &SandboxNativePool) -> bool {
    claim.request != native.request
        || claim.name.trim().is_empty()
        || claim.uid.trim().is_empty()
        || claim.resource_version.trim().is_empty()
        || claim
            .sandbox_name
            .as_deref()
            .is_some_and(|name| name.trim().is_empty())
}

fn claims_disagree(expected: &NativePoolClaim, observed: &NativePoolClaim) -> bool {
    observed.uid != expected.uid
        || observed.name != expected.name
        || (expected.sandbox_name.is_some() && observed.sandbox_name != expected.sandbox_name)
}

pub(super) fn native_pool_allocation_unresolved(
    home: &SandboxHome,
    native: &SandboxNativePool,
) -> bool {
    if native.claim.is_none() && !native.cleaned {
        return true;
    }
    if native
        .claim
        .as_ref()
        .is_some_and(|claim| claim_identity_invalid(claim, native))
    {
        return true;
    }
    if let Some(cleanup) = &native.cleanup {
        if cleanup
            .claim
            .as_ref()
            .is_some_and(|claim| claim_identity_invalid(claim, native))
            || native.claim.as_ref().is_some_and(|claim| {
                cleanup
                    .claim
                    .as_ref()
                    .is_none_or(|observed| claims_disagree(claim, observed))
            })
        {
            return true;
        }
    }
    home.receipt
        .as_ref()
        .and_then(|receipt| receipt.native_authority.as_deref())
        .is_some_and(|origin| {
            claim_identity_invalid(&origin.claim, native)
                || native
                    .claim
                    .as_ref()
                    .is_some_and(|claim| claims_disagree(claim, &origin.claim))
                || native.cleanup.as_ref().is_some_and(|cleanup| {
                    cleanup
                        .claim
                        .as_ref()
                        .is_none_or(|observed| claims_disagree(&origin.claim, observed))
                })
        })
}
