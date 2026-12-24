//! Definitions that move to `cma-core-store`.

use super::*;

#[async_trait::async_trait]
pub(crate) trait SandboxCredentialProvenance: Send + Sync {
    async fn require_ordinary(&self, sandbox_id: &SandboxId) -> Result<(), CredentialError>;
}
