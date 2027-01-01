//! Qualification-only boundary after a Warm Pool v2 provider Claim is created (FP2).
//!
//! The adapter exposes this boundary with `qualification-hooks`. The control plane installs one
//! observer per process; until it does, the boundary returns at once.
use std::sync::{Arc, OnceLock};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("warm_pool_qualification_spec.rs");

/// The verified Claim, as Kubernetes returned it and its lease records it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CreatedClaim<'a> {
    pub claim_key: &'a str,
    pub claim_name: &'a str,
    /// The UID of the Claim this create or replay verified.
    pub claim_uid: &'a str,
    pub sandbox_id: &'a str,
    /// The warm pool, named by its binding's definition digest.
    pub pool_id: &'a str,
    pub op_id: &'a str,
    pub op_fence: u64,
}

/// Observes a created and verified Claim before its adoption starts.
#[async_trait::async_trait]
pub trait ClaimCreatedHook: Send + Sync {
    async fn claim_created(&self, claim: CreatedClaim<'_>);
}

static HOOK: OnceLock<Arc<dyn ClaimCreatedHook>> = OnceLock::new();

/// Install this process's observer; `false` when one is already installed.
// formal: no decision — Return the observed success tag from the single native OnceLock installation.
pub fn install_claim_created_hook(hook: Arc<dyn ClaimCreatedHook>) -> bool {
    HOOK.set(hook).is_ok()
}

// formal: core — Notify only the installed observer with the exact verified Claim. | OnceLock and async trait boundary | Read the observer once, plan from its presence, and pass the planned Claim to that observer. | warm_pool_qualification::claim_created_plan
pub async fn claim_created(claim: CreatedClaim<'_>) {
    let hook = HOOK.get();
    if let (Some(hook), Some(claim)) = (hook, claim_created_plan(claim, hook.is_some())) {
        hook.claim_created(claim).await;
    }
}

// Rule — Submit the complete verified Claim exactly when a process-local hook was observed.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures claim_created_plan_rule(claim, installed, plan),
))]
pub fn claim_created_plan(claim: CreatedClaim<'_>, installed: bool) -> Option<CreatedClaim<'_>> {
    if installed {
        Some(claim)
    } else {
        None
    }
}
