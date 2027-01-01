//! Admit the same-image first leg of a scoped retained runtime update.

use crate::sandbox::ProviderRequest;

use super::retained_runtime_transition::invalid;
use super::{
    next_replacement_runtime_generation, runtime_update_agents_are_idle, Agent,
    RetainedRuntimeTransition, RetainedRuntimeTransitionRequest, Sandbox, SandboxModelError,
    SandboxRotationIdentity, SandboxRuntimeUpdateRequest, SandboxRuntimeUpdateState, SandboxStatus,
};
use crate::lifecycle::{ActiveOpLease, MajorOpKind};

impl<Request: ProviderRequest> Sandbox<Request> {
    /// Validate a retained-runtime proposal without allocating operation custody.
    pub fn validate_retained_runtime_transition(
        &self,
        request: &RetainedRuntimeTransitionRequest,
        agents: &[Agent],
    ) -> Result<u64, SandboxModelError> {
        self.validate()?;
        if request.sandbox_id != self.id
            || request.owner != self.owner
            || request.expected_revision != self.revision
            || self.status != SandboxStatus::Paused
            || self.revive_eligibility().is_err()
            || !self.supports_retained_runtime_update()
            || self.in_flight_operation().is_some()
            || self.lifecycle.unpublished_recovery.is_some()
            || self.open_runtime_update_request().is_some()
            || !runtime_update_agents_are_idle(agents)
            || agents.iter().any(|agent| agent.owner != self.owner)
        {
            return Err(invalid());
        }
        self.validate_retained_source(request)?;
        SandboxRotationIdentity::capture(self, agents)?;
        next_replacement_runtime_generation(self.lifecycle.runtime_generation_high_water, agents)
    }

    pub fn validate_retained_source(
        &self,
        request: &RetainedRuntimeTransitionRequest,
    ) -> Result<(), SandboxModelError> {
        let binding = self
            .lifecycle
            .suspended_runtime
            .as_ref()
            .ok_or_else(invalid)?;
        let home = self
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .ok_or_else(invalid)?;
        let predecessor = &request.predecessor;
        if request.policy_revision == 0
            || !cma_types::operation::valid_idempotency_key(request.grant_id.as_bytes())
            || home
                .receipt
                .native_authority
                .as_ref()
                .is_none_or(|origin| origin.sandbox_uid != predecessor.uid)
            || home.identity().map_err(|_| invalid())? != predecessor.home_identity
            || binding.provision_generation != Some(predecessor.generation)
            || binding.runtime_version != predecessor.image
            || !crate::profiles::valid_runtime_image(&predecessor.image)
            || !crate::binding::validation::valid_sha256(&predecessor.request_sha256)
            || !valid_resource_version(&predecessor.resource_version)
            || !request
                .target_config_digest
                .strip_prefix("sha256:")
                .is_some_and(crate::binding::validation::valid_sha256)
            || request.target_image.len() > 512
            || !crate::profiles::valid_runtime_image(&request.target_image)
            || (predecessor.image == request.target_image
                && predecessor.journal_recovery == request.journal_recovery)
        {
            return Err(invalid());
        }

        Ok(())
    }

    /// The store must validate and consume the scoped grant and fence the complete
    /// Agent and Workspace sets in the transaction that persists this successor.
    pub fn begin_retained_runtime_transition(
        &mut self,
        request: RetainedRuntimeTransitionRequest,
        agents: &[Agent],
        at: String,
        lease: ActiveOpLease,
    ) -> Result<RetainedRuntimeTransition, SandboxModelError> {
        let successor_generation = self.validate_retained_runtime_transition(&request, agents)?;
        self.validate_operation_successor(&lease, MajorOpKind::ReviveSandbox)?;
        let transition = RetainedRuntimeTransition {
            request,
            successor_generation,
            operation_id: lease.op_id.clone(),
        };
        let mut next = self.clone();
        next.begin_revive(at.clone(), lease)?;
        let target_version = transition.request.target_image.clone();
        next.hydrate_pending_followup_update(Some(target_version.clone()))?;
        next.lifecycle.settled_rollback_update = false;
        let state =
            next.lifecycle
                .runtime_update
                .get_or_insert_with(|| SandboxRuntimeUpdateState {
                    checked_at: at.clone(),
                    observed_version: target_version.clone(),
                    request: None,
                });
        state.request = Some(SandboxRuntimeUpdateRequest {
            target_version,
            requested_at: at.clone(),
            automatic: false,
            started_at: Some(at),
            completed_at: None,
            failed_at: None,
            failure: None,
            retained_transition: Some(Box::new(transition.clone())),
        });
        next.lifecycle.runtime_generation_high_water = successor_generation;
        next.validate()?;
        *self = next;
        Ok(transition)
    }
}

fn valid_resource_version(version: &str) -> bool {
    !version.is_empty() && version.len() <= 512 && !version.chars().any(char::is_control)
}
