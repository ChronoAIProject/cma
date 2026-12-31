use super::{sandboxes::read_sandbox, MongoSandboxStore};
use crate::sandbox::CredentialError;
use cma_sandbox_ops::credential_provenance::SandboxCredentialProvenance;
use layer2_core::SandboxId;

#[async_trait::async_trait]
impl SandboxCredentialProvenance for MongoSandboxStore {
    async fn require_ordinary(&self, sandbox_id: &SandboxId) -> Result<(), CredentialError> {
        if self
            .core()
            .ordinary_sandbox_credentials(sandbox_id, read_sandbox)
            .await
        {
            Ok(())
        } else {
            Err(CredentialError::Unavailable(
                "credential effects require the original Sandbox allocation and renewable human authority"
                    .into(),
            ))
        }
    }
}
