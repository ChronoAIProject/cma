use cma_core_store::credit_standing::CreditPreflight;
use layer2_core::ids::SandboxId;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{
    RuntimeMigrationAdmissionBasis, SandboxCustomRuntimeMigrationAdmission,
    SandboxImageRotationRequest, SandboxInactivityPauseRequest,
};
use layer2_core::sandbox::{
    runtime_update_agents_are_idle, RetainedRuntimeTransition, RetainedRuntimeTransitionRequest,
    Sandbox,
};
use layer2_core::DeterministicKeyTree;
use mongodb::bson::{doc, Bson, Document};
use mongodb::ClientSession;

use super::{
    ApplyError, LifecycleLoadError, MongoSandboxStore, SandboxStoreError, TransactionEventError,
    TransactionLogError,
};
use crate::store::sandbox_credit_admission_rules::{maintenance_image_target, MaintenanceImage};
use crate::store::agents::read_agent;
use crate::store::mongo_read_telemetry::Read;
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
        credit: Option<CreditPreflight>,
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

    // formal: core — Select the image from the projected maintenance request. | store::sandbox_credit_admission_rules::maintenance_image_target
    pub(super) fn image_update_target(&self) -> Option<&str> {
        maintenance_image_target(self.maintenance_image())
    }

    // formal: blocked — Preserve all six request tags and borrow the original image target. | layer2-core SandboxInactivityPauseRequest, SandboxImageRotationRequest, RuntimeMigrationAdmissionBasis, SandboxCustomRuntimeMigrationAdmission, RetainedRuntimeTransitionRequest and RetainedRuntimeTransition | Match the original MaintenanceRequest exhaustively and borrow its expected_runtime_version or migration.target_image before calling maintenance_image_target. | maintenance_image_projection_preserves_each_request_variant_and_target
    fn maintenance_image(&self) -> MaintenanceImage<'_> {
        match self {
            Self::Inactivity(_) => MaintenanceImage::Inactivity,
            Self::Rotation(request) => {
                MaintenanceImage::Rotation(&request.expected_runtime_version)
            }
            Self::FleetRotation(request, _) => {
                MaintenanceImage::FleetRotation(&request.expected_runtime_version)
            }
            Self::Custom(admission) => MaintenanceImage::Custom(&admission.migration.target_image),
            Self::RetainedTransition { .. } => MaintenanceImage::RetainedTransition,
            Self::RetainedTransitionAbort { .. } => MaintenanceImage::RetainedTransitionAbort,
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

    /// Align live sweep-start inactivity timestamps with the Mongo admission
    /// clock when they straddle a whole-second boundary, leaving synthetic-clock
    /// tests (>10s drift or earlier server clocks) untouched.
    pub(super) fn align_inactivity_clock(&self, admitted_at_ms: Option<i64>) -> Option<Self> {
        let Self::Inactivity(request) = self else {
            return None;
        };
        let at_secs = u64::try_from(admitted_at_ms?).ok()? / 1_000;
        let req_secs = layer2_core::seconds_from_rfc3339(&request.requested_at)?;
        if at_secs <= req_secs || at_secs - req_secs > 10 {
            return None;
        }
        let mut aligned = request.clone();
        let aligned_at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(at_secs);
        aligned.requested_at = layer2_core::rfc3339_at(aligned_at);
        Some(Self::Inactivity(aligned))
    }
}

impl MongoSandboxStore {
    /// The current placement owner of the Sandbox's shard owns the operations
    /// that maintenance admits for it.
    pub(in crate::store) fn sandbox_admission_member(
        &self,
        id: &SandboxId,
    ) -> Result<String, SandboxStoreError> {
        let shard = layer2_core::sandbox_shard_id(id.as_str());
        self.sandbox_admission_routing()
            .and_then(|routing| routing.snapshot(tokio::time::Instant::now()))
            .and_then(|view| view.owner_of(shard).map(|owner| owner.instance_id.clone()))
            .ok_or_else(|| {
                SandboxStoreError::Unavailable(
                    "Sandbox maintenance placement is unavailable".into(),
                )
            })
    }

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
        let agents = self
            .core()
            .load_sandbox_agents(&current.id, session, Read::find, read_agent)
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
        })?
        .map_err(|()| {
            LifecycleError::Domain(SandboxStoreError::Budget(
                layer2_core::budget::BudgetError::Unavailable,
            ))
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

impl From<LifecycleLoadError> for ApplyError {
    fn from(error: LifecycleLoadError) -> Self {
        match error {
            LifecycleLoadError::Domain(error) => Self::Domain(error),
            LifecycleLoadError::Driver(error) => Self::Driver(error),
        }
    }
}

impl From<TransactionEventError> for ApplyError {
    fn from(error: TransactionEventError) -> Self {
        match error {
            TransactionEventError::Domain(error) => Self::Domain(error),
            TransactionEventError::Driver(error) => Self::Driver(error),
        }
    }
}

impl From<TransactionLogError> for ApplyError {
    fn from(error: TransactionLogError) -> Self {
        match error {
            TransactionLogError::Domain(error) => Self::Domain(error),
            TransactionLogError::Driver(error) => Self::Driver(error),
        }
    }
}

pub(super) struct Admission {
    pub(super) member: String,
    pub(super) epoch: u64,
    pub(super) id: String,
    pub(super) at_ms: i64,
}

impl Admission {
    pub(super) fn observe(
        store: &MongoSandboxStore,
        row: &Document,
        sandbox: &Sandbox,
        request: &MaintenanceRequest,
        at_ms: Option<i64>,
    ) -> Result<Self, SandboxStoreError> {
        let (scope, key) = match request {
            MaintenanceRequest::Inactivity(_) => {
                ("sandbox-maintenance-pause", request.requested_at())
            }
            MaintenanceRequest::Rotation(request)
            | MaintenanceRequest::FleetRotation(request, _) => (
                "sandbox-maintenance-image-update",
                request.expected_runtime_version.as_str(),
            ),
            MaintenanceRequest::Custom(admission) => (
                "sandbox-maintenance-custom-image-update",
                admission.migration.request_key.as_str(),
            ),
            MaintenanceRequest::RetainedTransition { request, .. } => {
                ("sandbox-retained-runtime-grant", request.grant_id.as_str())
            }
            _ => return Err(SandboxStoreError::Conflict),
        };
        let member = store.sandbox_admission_member(&sandbox.id)?;
        let epoch = match row.get("owner_epoch") {
            Some(Bson::Int32(epoch)) if *epoch > 0 => *epoch as u64,
            Some(Bson::Int64(epoch)) if *epoch > 0 => *epoch as u64,
            None | Some(Bson::Null)
                if sandbox.status == layer2_core::sandbox::SandboxStatus::Paused =>
            {
                0
            }
            None => 1,
            _ => return Err(SandboxStoreError::Conflict),
        };
        let id = DeterministicKeyTree::ingress_scope_key(
            sandbox.owner.as_str(),
            scope,
            &format!("{}:{}:{key}", sandbox.id.as_str(), sandbox.revision),
        );
        let at_ms = at_ms.ok_or(SandboxStoreError::InvalidTransaction(
            "maintenance admission clock is missing",
        ))?;
        Ok(Self {
            member,
            epoch,
            id,
            at_ms,
        })
    }

    pub(super) fn operation_id(&self, sandbox: &Sandbox, kind: MajorOpKind) -> String {
        if kind == MajorOpKind::ReviveSandbox {
            return DeterministicKeyTree::new(sandbox.id.as_str(), &self.id, 0)
                .supervisor_operation_key("maintenance.revive")
                .to_string();
        }
        self.id.clone()
    }

    pub(super) fn lease(
        &self,
        sandbox: &Sandbox,
        kind: MajorOpKind,
    ) -> Result<ActiveOpLease, SandboxStoreError> {
        ActiveOpLease::successor(
            sandbox.operation_lease(),
            self.operation_id(sandbox, kind),
            kind,
            self.member.clone(),
            self.at_ms,
        )
        .ok_or(SandboxStoreError::Conflict)
    }
}

pub(super) async fn publish_retained_abort(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    current: &Sandbox,
    row: &Document,
    next: &Sandbox,
    mut predicate: Document,
) -> Result<cma_am_mongo_primitives::guarded::TransitionOutcome, ApplyError> {
    use cma_am_mongo_primitives::guarded::{transition_with_fence_where, GuardedWriteError};
    let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
    let lease = current.in_flight_operation().ok_or_else(conflict)?;
    let lease_bson = row.get_document("op_lease").map_err(|_| conflict())?;
    let epoch = match row.get("owner_epoch") {
        Some(value @ Bson::Int64(epoch)) if *epoch > 0 => value,
        Some(value @ Bson::Int32(epoch)) if *epoch > 0 => value,
        _ => return Err(conflict()),
    };
    // The dispatching worker writes its permit on this row before provider I/O.
    predicate.extend(doc! {
        "owner": current.owner.as_str(),
        "op_runtime_transition_permit": { "$exists": false },
        "op_revive_dispatch": { "$exists": false },
        "$expr": { "$and": [
            { "$eq": ["$op_lease", { "$literal": lease_bson }] },
            { "$eq": ["$owner_epoch", { "$literal": epoch }] },
        ] },
    });
    let mut fields =
        crate::store::sandboxes::sandbox_replacement_fields(next).map_err(ApplyError::Domain)?;
    fields.remove("op_lease");
    fields.insert("pending_followup_update", Bson::Null);
    transition_with_fence_where(
        &store.sandboxes,
        session,
        current.id.as_str(),
        lease.op_fence,
        current.status.as_str(),
        crate::store::work_schema::query(predicate),
        doc! { "$set": fields },
    )
    .await
    .map_err(|error| match error {
        GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
        GuardedWriteError::Invalid(message) => {
            ApplyError::Domain(SandboxStoreError::Corrupt(message))
        }
    })
}

#[cfg(test)]
#[path = "request_credit_tests.rs"]
mod request_credit_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::sandbox::store::InactivityPauseCause;

    fn inactivity_request(requested_at: &str) -> MaintenanceRequest {
        MaintenanceRequest::Inactivity(SandboxInactivityPauseRequest {
            sandbox_id: SandboxId("sbx_clock_align".into()),
            requested_at: requested_at.into(),
            pause_after_seconds: 900,
            auto_pause_enabled: true,
            expected_policy_revision: None,
            cause: InactivityPauseCause::Inactivity,
        })
    }

    #[test]
    fn align_inactivity_clock_handles_live_drift_same_second_and_synthetic_clocks() {
        let request = inactivity_request("2026-12-06T21:40:00Z");
        let base_secs = layer2_core::seconds_from_rfc3339("2026-12-06T21:40:00Z").unwrap();
        let base_ms = i64::try_from(base_secs * 1_000).unwrap();

        let drifted = request
            .align_inactivity_clock(Some(base_ms + 1_150))
            .expect("+1s live drift must align");
        assert_eq!(drifted.requested_at(), "2026-12-06T21:40:01Z");

        let max_drift = request
            .align_inactivity_clock(Some(base_ms + 10_999))
            .expect("+10s drift within bound must align");
        assert_eq!(max_drift.requested_at(), "2026-12-06T21:40:10Z");

        assert!(request.align_inactivity_clock(Some(base_ms)).is_none());
        assert!(request
            .align_inactivity_clock(Some(base_ms + 999))
            .is_none());
        assert!(request
            .align_inactivity_clock(Some(base_ms - 1_000))
            .is_none());
        assert!(request
            .align_inactivity_clock(Some(base_ms - 60_000))
            .is_none());
        assert!(request
            .align_inactivity_clock(Some(base_ms + 11_000))
            .is_none());
        assert!(request.align_inactivity_clock(None).is_none());
    }
}
