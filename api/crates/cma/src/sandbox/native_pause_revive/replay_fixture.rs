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
        let generation = source.provision_generation.unwrap();
        let home = &current.retained_home_recovery().unwrap().home_identity;
        use cma_operation_runner::fenced_timeout::{
            QuiescenceAuthority, QuiescenceEvidence, QuiescenceProof,
        };
        assert!(QuiescenceProof::confirm(
            &operation,
            QuiescenceEvidence::Allocation {
                authority: QuiescenceAuthority {
                    action_key: operation.quiescence_key().to_string(),
                    runtime_generation: operation.runtime_generation,
                    owner_member: operation.lease.owner_member.clone(),
                    owner_epoch: operation.owner_epoch,
                },
                target: operation.quiescence_target.clone(),
                late_requests_fenced: true,
                inventory_complete: true,
                surviving_pods: 0,
            },
        )
        .is_some());
        layer2_core::sandbox::store::prepare_retained_revive_rollback(
            current,
            source,
            home,
            generation,
            operation.runtime_generation,
            at,
        )
    }
}
