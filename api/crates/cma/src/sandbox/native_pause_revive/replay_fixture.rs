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

impl super::RetainedReviveRollback {
    pub(in crate::sandbox) fn fixture_paused_after_refusal(
        current: &layer2_core::sandbox::Sandbox,
        operation: super::OperationContext,
        at: &str,
    ) -> Result<layer2_core::sandbox::Sandbox, SandboxStoreError> {
        let source = current.retained_runtime_binding().unwrap().clone();
        let rollback = Self {
            suspended_generation: source.provision_generation.unwrap(),
            home_identity: current
                .retained_home_recovery()
                .unwrap()
                .home_identity
                .clone(),
            operation,
            source,
        };
        assert!(rollback.quiescence_proof(&rollback.operation).is_some());
        rollback.prepare_publication(current, at)
    }
}
