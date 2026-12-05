//! Qualification-only boundary after a Warm Pool v2 provider Claim is created (FP2).
//!
//! Compiled only with `qualification-hooks`. The control plane installs one
//! observer per process; until it does, the boundary returns at once.
use std::sync::{Arc, OnceLock};

/// Observes a created and verified Claim before its adoption starts.
#[async_trait::async_trait]
pub trait ClaimCreatedHook: Send + Sync {
    async fn claim_created(&self, claim_key: &str, sandbox_id: &str, op_id: &str, op_fence: u64);
}

static HOOK: OnceLock<Arc<dyn ClaimCreatedHook>> = OnceLock::new();

/// Install this process's observer; `false` when one is already installed.
pub fn install_claim_created_hook(hook: Arc<dyn ClaimCreatedHook>) -> bool {
    HOOK.set(hook).is_ok()
}

pub(crate) async fn claim_created(claim_key: &str, sandbox_id: &str, op_id: &str, op_fence: u64) {
    if let Some(hook) = HOOK.get() {
        hook.claim_created(claim_key, sandbox_id, op_id, op_fence)
            .await;
    }
}
