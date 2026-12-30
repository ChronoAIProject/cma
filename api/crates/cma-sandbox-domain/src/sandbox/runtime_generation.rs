//! Persisted provider allocation authority, independent of live Agent membership.

use crate::sandbox::ProviderRequest;

use super::{RuntimeBinding, Sandbox, SandboxModelError};
use crate::lifecycle::{MajorOpKind, OpExecPhase};
use crate::runtime_generation_policy::{plan_runtime_generation, RuntimeGenerationPlan};

pub use crate::runtime_reservation::SandboxRuntimeProvisionReservation;

impl<Request: ProviderRequest> Sandbox<Request> {
    /// Reserve the successor generation before provider I/O under the admitted Revive.
    /// Repeated requests under the same operation reuse the durable reservation.
    // formal: open — Prove held operation and the exact successor writes around plan_runtime_generation.
    pub fn reserve_lifecycle_runtime_generation(
        &mut self,
        minimum_generation: u64,
        holder: &str,
        fence: u64,
        at: String,
    ) -> Result<u64, SandboxModelError> {
        self.validate()?;
        self.require_unpublished_runtime_quiescence()?;
        let lease = self
            .in_flight_operation()
            .filter(|lease| {
                matches!(
                    lease.op_kind,
                    MajorOpKind::ReviveSandbox | MajorOpKind::UpdateSandboxImage
                ) && lease.phase == OpExecPhase::Executing
                    && lease.owner_member == holder
                    && lease.op_fence == fence
            })
            .ok_or_else(invalid_generation)?;
        if self.runtime.is_some() {
            return Err(invalid_generation());
        }
        let plan = plan_runtime_generation(
            self.lifecycle
                .runtime_provision
                .as_ref()
                .map(|held| held.generation),
            self.admitted_retained_runtime_transition()
                .map(|transition| transition.successor_generation),
            self.lifecycle.runtime_generation_high_water,
            minimum_generation,
        );
        let generation = match plan {
            RuntimeGenerationPlan::Replay(generation) => return Ok(generation),
            RuntimeGenerationPlan::Reserve(generation) => generation,
            RuntimeGenerationPlan::Refuse => return Err(invalid_generation()),
        };
        if cma_types::seconds_from_rfc3339(&at).is_none() {
            return Err(invalid_generation());
        }
        let mut next = self.clone();
        next.lifecycle.runtime_generation_high_water = generation;
        next.lifecycle.runtime_provision = Some(SandboxRuntimeProvisionReservation {
            operation_id: lease.op_id.clone(),
            generation,
        });
        next.work.reset_schedule(at.clone());
        next.updated_at = at;
        next.revision = next
            .revision
            .checked_add(1)
            .ok_or_else(invalid_generation)?;
        next.validate()?;
        *self = next;
        Ok(generation)
    }

    /// Record a provider-observed generation only after exact binding adoption.
    pub fn record_adopted_runtime_generation(
        &mut self,
        expected_runtime: &RuntimeBinding,
        generation: u64,
        at: String,
    ) -> Result<(), SandboxModelError> {
        self.validate()?;
        if generation == 0
            || self.runtime.as_ref() != Some(expected_runtime)
            || cma_types::seconds_from_rfc3339(&at).is_none()
            || expected_runtime
                .provision_generation
                .is_some_and(|known| known != generation)
        {
            return Err(invalid_generation());
        }
        if expected_runtime.provision_generation == Some(generation) {
            return Ok(());
        }
        let mut next = self.clone();
        next.runtime
            .as_mut()
            .ok_or_else(invalid_generation)?
            .provision_generation = Some(generation);
        next.lifecycle.runtime_generation_high_water =
            next.lifecycle.runtime_generation_high_water.max(generation);
        next.revision = next
            .revision
            .checked_add(1)
            .ok_or_else(invalid_generation)?;
        next.updated_at = at;
        next.validate()?;
        *self = next;
        Ok(())
    }

    /// Generic persistence paths must never erase known provider authority.
    pub fn validate_runtime_generation_successor(
        &self,
        next: &Sandbox<Request>,
    ) -> Result<(), SandboxModelError> {
        self.validate_unpublished_recovery_successor(next)?;
        if self.lifecycle.runtime_image_origin != next.lifecycle.runtime_image_origin {
            return Err(SandboxModelError::invalid_value(
                "sandbox.runtime_image_origin",
            ));
        }
        next.validate_runtime_generation()?;
        if next.lifecycle.runtime_generation_high_water
            < self.lifecycle.runtime_generation_high_water
        {
            return Err(invalid_generation());
        }
        if let (Some(current), Some(binding)) = (&self.runtime, &next.runtime) {
            if current.runtime_id == binding.runtime_id
                && current.boot_id.is_some()
                && current.boot_id != binding.boot_id
            {
                return Err(invalid_generation());
            }
            if current.runtime_id == binding.runtime_id
                && current.provision_generation.is_some()
                && current.provision_generation != binding.provision_generation
            {
                return Err(invalid_generation());
            }
        }
        if let Some(binding) = next.runtime.as_ref() {
            let different_handle = self
                .runtime
                .as_ref()
                .is_none_or(|current| current.runtime_id != binding.runtime_id);
            if different_handle
                && match binding.provision_generation {
                    Some(generation) => generation < self.lifecycle.runtime_generation_high_water,
                    None => self.lifecycle.runtime_generation_high_water > 0,
                }
            {
                return Err(invalid_generation());
            }
        }
        Ok(())
    }

    pub fn validate_runtime_generation(&self) -> Result<(), SandboxModelError> {
        let high_water = self.lifecycle.runtime_generation_high_water;
        if self.runtime.as_ref().is_some_and(|runtime| {
            !runtime.valid_boot_id()
                || (runtime.boot_id.is_some()
                    && self
                        .lifecycle
                        .home
                        .as_ref()
                        .and_then(|home| home.attachment())
                        .is_none())
        }) {
            return Err(invalid_generation());
        }
        if self
            .runtime
            .as_ref()
            .and_then(|runtime| runtime.provision_generation)
            .is_some_and(|generation| generation == 0 || generation > high_water)
        {
            return Err(invalid_generation());
        }
        if let Some(reservation) = self.lifecycle.runtime_provision.as_ref() {
            if self.runtime.is_some()
                || reservation.generation == 0
                || reservation.generation != high_water
                || self.in_flight_operation().is_none_or(|lease| {
                    !matches!(
                        lease.op_kind,
                        MajorOpKind::ReviveSandbox | MajorOpKind::UpdateSandboxImage
                    ) || lease.op_id != reservation.operation_id
                })
            {
                return Err(invalid_generation());
            }
        }
        Ok(())
    }
}

const fn invalid_generation() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.runtime_generation")
}
