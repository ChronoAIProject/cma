//! Persisted provider allocation authority, independent of live Agent membership.

use crate::sandbox::ProviderRequest;

use super::{RuntimeBinding, Sandbox, SandboxModelError};
use crate::lifecycle::{MajorOpKind, OpExecPhase};
use crate::retained_runtime_migration::runtime_image_origin_preserved;
use crate::runtime_generation_validation::{runtime_boot_custody_allowed, RuntimeHomeCustody};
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
    // formal: open — Prove candidate validation and publication after the exact adoption write plan.
    pub fn record_adopted_runtime_generation(
        &mut self,
        expected_runtime: &RuntimeBinding,
        generation: u64,
        at: String,
    ) -> Result<(), SandboxModelError> {
        self.validate()?;
        use crate::runtime_generation_validation::{plan_runtime_adoption, RuntimeAdoptionPlan};
        let plan = plan_runtime_adoption(
            self.runtime.as_ref(),
            expected_runtime,
            generation,
            cma_types::seconds_from_rfc3339(&at),
            self.lifecycle.runtime_generation_high_water,
            self.revision,
        );
        let (generation_high_water, next_revision) = match plan {
            RuntimeAdoptionPlan::Replay => return Ok(()),
            RuntimeAdoptionPlan::Refuse => return Err(invalid_generation()),
            RuntimeAdoptionPlan::Update {
                generation_high_water,
                next_revision,
            } => (generation_high_water, next_revision),
        };
        let mut next = self.clone();
        next.runtime
            .as_mut()
            .ok_or_else(invalid_generation)?
            .provision_generation = Some(generation);
        next.lifecycle.runtime_generation_high_water = generation_high_water;
        next.revision = next_revision;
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
        if !runtime_image_origin_preserved(
            self.lifecycle.runtime_image_origin,
            next.lifecycle.runtime_image_origin,
        ) {
            return Err(SandboxModelError::invalid_value(
                "sandbox.runtime_image_origin",
            ));
        }
        next.validate_runtime_generation()?;
        if !crate::runtime_binding::runtime_generation_successor_allowed(
            self.runtime.as_ref(),
            next.runtime.as_ref(),
            self.lifecycle.runtime_generation_high_water,
            next.lifecycle.runtime_generation_high_water,
        ) {
            return Err(invalid_generation());
        }
        Ok(())
    }

    // formal: core — Check boot custody first, then generation and reservation custody on the original records. | runtime_generation_validation::runtime_boot_custody_allowed, runtime_generation_validation::runtime_generation_record_allowed
    pub fn validate_runtime_generation(&self) -> Result<(), SandboxModelError> {
        let high_water = self.lifecycle.runtime_generation_high_water;
        let home = self.lifecycle.home.as_ref().map(|home| RuntimeHomeCustody {
            released: home.released,
            has_receipt: home.receipt.is_some(),
        });
        if !runtime_boot_custody_allowed(self.runtime.as_ref(), home) {
            return Err(invalid_generation());
        }
        let reservation = self.lifecycle.runtime_provision.as_ref();
        let lease = reservation.and_then(|_| self.in_flight_operation());
        if !crate::runtime_generation_validation::runtime_generation_record_allowed(
            self.runtime.as_ref(),
            high_water,
            reservation,
            lease,
        ) {
            return Err(invalid_generation());
        }
        Ok(())
    }
}

const fn invalid_generation() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.runtime_generation")
}
