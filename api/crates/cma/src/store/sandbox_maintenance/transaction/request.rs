use layer2_core::ids::SandboxId;
use layer2_core::sandbox::store::{
    RuntimeMigrationAdmissionBasis, SandboxCustomRuntimeMigrationAdmission,
    SandboxImageRotationRequest, SandboxInactivityPauseRequest,
};
use layer2_core::sandbox::{
    runtime_update_agents_are_idle, RetainedRuntimeTransition, RetainedRuntimeTransitionRequest,
    Sandbox,
};
use mongodb::ClientSession;

use super::{load_sandbox_agents, ApplyError, MongoSandboxStore, SandboxStoreError};
use crate::store::sandbox_transactions::ApplyError as LifecycleError;

pub(in crate::store::sandbox_maintenance) enum MaintenanceRequest {
    Inactivity(SandboxInactivityPauseRequest),
    Rotation(SandboxImageRotationRequest),
    FleetRotation(
        SandboxImageRotationRequest,
        Box<RuntimeMigrationAdmissionBasis>,
    ),
    Custom(Box<SandboxCustomRuntimeMigrationAdmission>),
    RetainedTransition {
        request: Box<RetainedRuntimeTransitionRequest>,
        requested_at: String,
    },
    RetainedTransitionAbort {
        receipt: Box<RetainedRuntimeTransition>,
        requested_at: String,
    },
}

impl MaintenanceRequest {
    pub(in crate::store::sandbox_maintenance) fn requires_desktop_guard(&self) -> bool {
        matches!(self, Self::FleetRotation(..) | Self::Custom(_))
    }
    pub(in crate::store::sandbox_maintenance) fn basis(
        &self,
    ) -> Option<&RuntimeMigrationAdmissionBasis> {
        match self {
            Self::FleetRotation(_, basis) => Some(basis),
            Self::Custom(admission) => Some(&admission.basis),
            _ => None,
        }
    }

    pub(in crate::store::sandbox_maintenance) fn sandbox_id(&self) -> &SandboxId {
        match self {
            Self::Inactivity(request) => &request.sandbox_id,
            Self::Rotation(request) | Self::FleetRotation(request, _) => &request.sandbox_id,
            Self::Custom(admission) => admission.sandbox_id(),
            Self::RetainedTransition { request, .. } => &request.sandbox_id,
            Self::RetainedTransitionAbort { receipt, .. } => &receipt.request.sandbox_id,
        }
    }

    pub(in crate::store::sandbox_maintenance) fn requested_at(&self) -> &str {
        match self {
            Self::Inactivity(request) => &request.requested_at,
            Self::Rotation(request) | Self::FleetRotation(request, _) => &request.requested_at,
            Self::Custom(admission) => &admission.basis.admitted_at,
            Self::RetainedTransition { requested_at, .. }
            | Self::RetainedTransitionAbort { requested_at, .. } => requested_at,
        }
    }
}

impl MongoSandboxStore {
    /// Use the same participant writes as maintenance admission so a turn
    /// committed after the snapshot forces the image-update attempt to retry.
    pub(in crate::store) async fn fence_image_update_idle(
        &self,
        current: &Sandbox,
        at: &str,
        session: &mut ClientSession,
    ) -> Result<(), LifecycleError> {
        use super::super::evidence;
        use crate::store::agent_conversation_store::ApplyError as BudgetError;
        use crate::store::settings_barrier;
        let conflict = || LifecycleError::Domain(SandboxStoreError::Conflict);
        let now = layer2_core::seconds_from_rfc3339(at).ok_or_else(conflict)?;
        let agents = load_sandbox_agents(self, &current.id, session)
            .await
            .map_err(ApplyError::from)
            .map_err(maintenance_error)?;
        if !runtime_update_agents_are_idle(&agents)
            || agents
                .iter()
                .any(|agent| agent.owner != current.owner || agent.sandbox_id != current.id)
            || evidence::queued_control(self, &current.id, session)
                .await
                .map_err(maintenance_error)?
            || !evidence::agent_commands_clear(self, &agents, session)
                .await
                .map_err(maintenance_error)?
            || evidence::open_session(self, current, at, session)
                .await
                .map_err(maintenance_error)?
            || !evidence::fence_idle_workspaces(self, current, session)
                .await
                .map_err(maintenance_error)?
        {
            return Err(conflict());
        }
        let protected =
            settings_barrier::acquire(&self.budget_settings, self.initial_settings, session)
                .await
                .map_err(|error| match error {
                    settings_barrier::Error::Driver(error) => LifecycleError::Driver(error),
                    settings_barrier::Error::Unreadable => LifecycleError::Domain(
                        SandboxStoreError::Budget(layer2_core::budget::BudgetError::Unavailable),
                    ),
                })?;
        crate::store::budget::require_open_protected(
            &self.budget_settings,
            &self.model_budget,
            &protected,
            now,
            layer2_core::admission::AdmissionCause::Fresh,
            self.platform_counter_shards,
            session,
        )
        .await
        .map_err(|error| match error {
            BudgetError::Domain(error) => LifecycleError::Domain(error),
            BudgetError::Driver(error) => LifecycleError::Driver(error),
        })?;
        evidence::fence_agents(self, &agents, session)
            .await
            .map_err(maintenance_error)
    }
}

fn maintenance_error(error: ApplyError) -> LifecycleError {
    match error {
        ApplyError::Domain(error) => LifecycleError::Domain(error),
        ApplyError::Driver(error) => LifecycleError::Driver(error),
    }
}
