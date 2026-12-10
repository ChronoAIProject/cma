use super::RetainedReviveBatch;
use layer2_core::sandbox::store::SandboxStoreError;
use sha2::{Digest, Sha256};

impl RetainedReviveBatch {
    pub(in crate::sandbox) fn fixture_replay_identity(
        &self,
    ) -> Result<(String, String), SandboxStoreError> {
        let encoded = serde_json::to_vec(self.dispatched.receipt())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        Ok((
            self.payload_sha256.clone(),
            format!("{:x}", Sha256::digest(encoded)),
        ))
    }
}
