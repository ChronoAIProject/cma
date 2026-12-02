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
    load_sandbox_agents, ApplyError, LifecycleLoadError, MongoSandboxStore, SandboxStoreError,
    TransactionEventError, TransactionLogError,
};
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

    pub(super) fn image_update_target(&self) -> Option<&str> {
        match self {
            Self::Rotation(request) | Self::FleetRotation(request, _) => {
                Some(&request.expected_runtime_version)
            }
            Self::Custom(admission) => Some(&admission.migration.target_image),
            _ => None,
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
        let shard = layer2_core::sandbox_shard_id(sandbox.id.as_str());
        let member = store
            .sandbox_admission_routing()
            .and_then(|routing| routing.snapshot(tokio::time::Instant::now()))
            .and_then(|view| view.owner_of(shard).map(|owner| owner.instance_id.clone()))
            .ok_or_else(|| {
                SandboxStoreError::Unavailable(
                    "Sandbox maintenance placement is unavailable".into(),
                )
            })?;
        let epoch = match row.get("owner_epoch") {
            Some(Bson::Int32(epoch)) if *epoch > 0 => *epoch as u64,
            Some(Bson::Int64(epoch)) if *epoch > 0 => *epoch as u64,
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
pub(super) async fn apply_in_scope(
    store: &MongoSandboxStore,
    mut scope: crate::store::agent_log_segments::transaction_scope::TransactionScope<'_>,
    preparation: super::MaintenancePreparation<'_>,
) -> Result<super::MaintenanceReceipt, ApplyError> {
    let request = preparation.request;
    scope
        .prepare_sandbox_maintenance(store, preparation)
        .await?
        .apply(
            store,
            super::scoped::MaintenanceTransaction::Scoped(scope),
            request,
        )
        .await
}

#[cfg(test)]
pub(in crate::store::sandbox_maintenance) async fn pin_sandbox_snapshot_for_test<'session>(
    store: &MongoSandboxStore,
    session: &'session mut ClientSession,
    sandbox: &SandboxId,
) -> (
    crate::store::agent_log_segments::transaction_scope::TransactionScope<'session>,
    i64,
) {
    use crate::store::agent_log_segments::transaction_scope::TransactionScope;

    let now_ms = store
        .sandbox_phases("paused")
        .server_time_ms()
        .await
        .unwrap();
    let mut scope = TransactionScope::start(session).await.unwrap();
    assert!(scope
        .find_one(&store.sandboxes, doc! {"_id": sandbox.as_str()})
        .await
        .unwrap()
        .is_some());
    (scope, now_ms)
}

#[cfg(test)]
pub(in crate::store::sandbox_maintenance) async fn apply_custom_in_scope_for_test(
    store: &MongoSandboxStore,
    scope: crate::store::agent_log_segments::transaction_scope::TransactionScope<'_>,
    request: &MaintenanceRequest,
    now_ms: i64,
) -> Result<super::MaintenanceReceipt, ApplyError> {
    apply_in_scope(
        store,
        scope,
        super::MaintenancePreparation {
            request,
            sources: None,
            failure_policy: super::IntegrityFailurePolicy::Quarantine,
            admitted_at_ms: Some(now_ms),
        },
    )
    .await
}
