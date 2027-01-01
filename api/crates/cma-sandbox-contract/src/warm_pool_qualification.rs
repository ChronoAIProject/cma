//! Qualification-only boundary after a Warm Pool v2 provider Claim is created (FP2).
//!
//! Compiled only with `qualification-hooks`. The control plane installs one
//! observer per process; until it does, the boundary returns at once.
use std::sync::{Arc, OnceLock};

/// The verified Claim, as Kubernetes returned it and its lease records it.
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
// formal: blocked — Report whether the one process-local observer was installed. | OnceLock installation | Use the single shared slot's result directly. | claim_and_adopt_once_obeys_http_budget_rejects_contract3_and_replays_idempotently
pub fn install_claim_created_hook(hook: Arc<dyn ClaimCreatedHook>) -> bool {
    HOOK.set(hook).is_ok()
}

#[doc(hidden)]
// formal: blocked — Notify the installed observer once for this verified Claim. | OnceLock read and async observer call | Keep the original caller order and borrowed Claim evidence. | claim_and_adopt_once_obeys_http_budget_rejects_contract3_and_replays_idempotently
pub async fn claim_created(claim: CreatedClaim<'_>) {
    if let Some(hook) = HOOK.get() {
        hook.claim_created(claim).await;
    }
}
