//! Explicit lifecycle creation alone consumes capacity, atomically with ownership.
use super::{
    document,
    model::{Ownership, Record},
    read, NativePreparedPlan,
};
use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::sandbox_admission::AdmissionError;
use crate::store::sandbox_mongo::MongoSandboxStore;
use futures_util::TryStreamExt;
use layer2_core::profiles::{WorkspaceProfileRef, WorkspaceProfileSnapshot};
use layer2_core::sandbox::binding::ProviderBinding;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxAdmission;
use layer2_core::sandbox::{Sandbox, SandboxOrigin, SandboxStoreError, Workspace, WorkspaceOrigin};
use layer2_core::WorkspaceId;
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession,
};

const COLD_WORKSPACE: &str = "op_create_workspace";

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct AdmittedColdWorkspace {
    id: WorkspaceId,
    profile: WorkspaceProfileSnapshot,
}

impl AdmittedColdWorkspace {
    fn read(row: &Document) -> Result<Self, SandboxStoreError> {
        let document = row
            .get_document(COLD_WORKSPACE)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let seed: Self = mongodb::bson::deserialize_from_document(document.clone())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        if seed.id.as_str().trim().is_empty() {
            return Err(SandboxStoreError::Corrupt(
                "cold create Workspace pin has a blank ID".into(),
            ));
        }
        Ok(seed)
    }
}

pub(super) fn require_cold_workspace_pin(
    row: &Document,
    workspace: &layer2_core::sandbox::Workspace,
) -> Result<(), SandboxStoreError> {
    let stored = AdmittedColdWorkspace::read(row)?;
    if stored.id != workspace.id || stored.profile != workspace.profile {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

#[path = "cold_workspace.rs"]
mod cold_workspace;
#[path = "admission_transfer.rs"]
mod transfer;
pub(super) use transfer::publish_additional_workspaces;

impl MongoSandboxStore {
    pub(in crate::store) fn cold_workspace_reservation_id(
        row: &Document,
        sandbox: &Sandbox,
        workspace: &Workspace,
    ) -> Result<Option<WorkspaceId>, SandboxStoreError> {
        if workspace.origin != (WorkspaceOrigin::SandboxProfile { index: 0 })
            || !matches!(&sandbox.origin, SandboxOrigin::Lifecycle { operation_id }
                if sandbox.accepts_lifecycle_bootstrap(operation_id))
            || !sandbox
                .operation_lease()
                .is_some_and(|lease| lease.op_kind == MajorOpKind::ProvisionSandbox)
        {
            return Ok(None);
        }
        let seed = AdmittedColdWorkspace::read(row)?;
        if seed.profile != workspace.profile {
            return Err(SandboxStoreError::WorkspaceOriginConflict);
        }
        Ok(Some(seed.id))
    }

    /// Capture the initial Workspace while the caller still owns admission, its
    /// protected settings snapshot and any binding admission fence.
    pub(in crate::store) async fn pin_cold_create_workspace(
        &self,
        tx: &mut ClientSession,
        admission: &SandboxAdmission,
        ctx: &OperationContext,
        default_profile: &WorkspaceProfileRef,
        parent: &mut Document,
    ) -> Result<(), AdmissionError> {
        let missing = || domain(SandboxStoreError::Conflict);
        let seed = if let Some(fence) = &admission.binding {
            // The binding admission CAS already serialized this read with
            // environment replacement and retirement in the same session.
            let row = self
                .bindings
                .records
                .find_one(doc! {"_id": &fence.binding_id})
                .session(&mut *tx)
                .await
                .map_err(AdmissionError::Driver)?
                .ok_or_else(missing)?;
            let binding: ProviderBinding = crate::store::sandbox_mongo::read_record(&row)
                .map_err(|error| domain(SandboxStoreError::Corrupt(error)))?;
            fence
                .require_sandbox(&binding, &admission.sandbox)
                .map_err(domain)?;
            let content = binding
                .profile
                .environment
                .as_ref()
                .ok_or_else(missing)?
                .workspace
                .clone();
            // This is the immutable profile already owned by the binding.
            let identity = layer2_core::profiles::content_digest(&(
                &binding.binding_id,
                &binding.owner,
                &content,
            ))
            .map_err(corrupt)?;
            let profile = WorkspaceProfileSnapshot {
                id: layer2_core::WorkspaceProfileId(format!("wkp_{identity}")),
                revision: 1,
                digest: layer2_core::profiles::content_digest(&content).map_err(corrupt)?,
                content,
            };
            AdmittedColdWorkspace {
                id: binding.workspace_id,
                profile,
            }
        } else {
            let reference = admission
                .sandbox
                .profile
                .content
                .workspace_profiles
                .first()
                .unwrap_or(default_profile);
            let database = self.client.database(&self.sandboxes.namespace().db);
            let row = database.collection::<Document>(crate::store::sandbox_mongo::WORKSPACE_PROFILE_REVISIONS)
                .find_one(doc! {"profile_id": reference.id.as_str(), "revision": i64::from(reference.revision)})
                .session(&mut *tx).await.map_err(AdmissionError::Driver)?.ok_or_else(missing)?;
            let revision = crate::store::workspace_profiles::read_revision(&row)
                .map_err(|error| domain(SandboxStoreError::Corrupt(error.to_string())))?;
            if revision.profile_id != reference.id || revision.revision != reference.revision {
                return Err(domain(SandboxStoreError::Corrupt(
                    "cold create Workspace profile revision changed".into(),
                )));
            }
            AdmittedColdWorkspace {
                id: ctx.keys().bootstrap_workspace_id(0),
                profile: WorkspaceProfileSnapshot::from(&revision),
            }
        };
        transfer::pin_additional_workspaces(self, tx, admission, ctx, parent).await?;
        seed.profile
            .content
            .validate()
            .map_err(|error| domain(SandboxStoreError::Corrupt(error.to_string())))?;
        parent.insert(
            COLD_WORKSPACE,
            mongodb::bson::serialize_to_document(&seed)
                .map_err(|error| domain(SandboxStoreError::Corrupt(error.to_string())))?,
        );
        Ok(())
    }

    pub(crate) async fn read_executing_create(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<Sandbox>, SandboxStoreError> {
        self.executing_create_row(ctx)
            .await?
            .as_ref()
            .map(crate::store::sandboxes::read_sandbox)
            .transpose()
    }

    pub(crate) async fn read_rollback_create(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<(Sandbox, bool)>, SandboxStoreError> {
        use crate::store::sandbox_admission::atomic_create::{cold_home_dispatch, HOME_DISPATCH};
        if ctx.lease.phase != OpExecPhase::FencingRollback
            || !matches!(
                ctx.lease.op_kind,
                MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox
            )
        {
            return Err(SandboxStoreError::Conflict);
        }
        let query = crate::store::work_schema::sandbox_phase_filter(
            "provisioning",
            ctx,
            OpExecPhase::FencingRollback,
            true,
        )?;
        let Some(row) = self
            .sandboxes
            .find_one(query)
            .read_concern(mongodb::options::ReadConcern::majority())
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        else {
            return Ok(None);
        };
        let sandbox = crate::store::sandboxes::read_sandbox(&row)?;
        let dispatched = match row.get(HOME_DISPATCH) {
            None => false,
            Some(Bson::Document(marker)) => {
                let home = sandbox
                    .lifecycle
                    .home
                    .as_deref()
                    .ok_or(SandboxStoreError::Conflict)?;
                if marker != &cold_home_dispatch(ctx, &home.request)? {
                    return Err(SandboxStoreError::Conflict);
                }
                true
            }
            Some(_) => return Err(SandboxStoreError::Conflict),
        };
        Ok(Some((sandbox, dispatched)))
    }

    pub(crate) async fn read_cold_create_workspace(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<(Sandbox, WorkspaceId, WorkspaceProfileSnapshot)>, SandboxStoreError> {
        if ctx.lease.op_kind != MajorOpKind::ProvisionSandbox {
            return Err(SandboxStoreError::Conflict);
        }
        let Some(row) = self.executing_create_row(ctx).await? else {
            return Ok(None);
        };
        let parent = crate::store::sandboxes::read_sandbox(&row)?;
        let seed = AdmittedColdWorkspace::read(&row)?;
        Ok(Some((parent, seed.id, seed.profile)))
    }

    pub(in crate::store) async fn executing_create_row(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<Document>, SandboxStoreError> {
        let phase = crate::store::work_schema::sandbox_phase_filter(
            "provisioning",
            ctx,
            OpExecPhase::Executing,
            true,
        )?;
        self.sandboxes
            .find_one(doc! {"$and": [phase,
                {"$expr": {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.deadline_at_ms"]}}
            ]})
            .read_concern(mongodb::options::ReadConcern::majority())
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(in crate::store) enum ClaimOutcome {
    Claimed,
    Miss(&'static str),
    Busy,
}

pub(in crate::store) async fn claim_ready(
    store: &MongoSandboxStore,
    sandbox: &mut Sandbox,
    at: &str,
    session: &mut mongodb::ClientSession,
) -> Result<ClaimOutcome, AdmissionError> {
    let SandboxOrigin::Lifecycle { operation_id } = &sandbox.origin else {
        return Ok(ClaimOutcome::Miss("miss_ineligible_origin"));
    };
    let machine = sandbox
        .profile
        .content
        .environment_variables
        .iter()
        .any(|e| e.name == "CMA_MACHINE_INCLUDED" && e.value == "1");
    if store.default_pool_holds.lane(machine) {
        return Ok(ClaimOutcome::Miss("miss_default_pool_held"));
    }
    let target_id = if machine { "machine-target" } else { "target" };
    let Some(target) = store
        .native_prepared
        .find_one(doc! {"_id":target_id,"target":{"$gt":0}})
        .session(&mut *session)
        .await
        .map_err(AdmissionError::Driver)?
    else {
        return Ok(ClaimOutcome::Miss("miss_target_disabled"));
    };
    let desired: NativePreparedPlan =
        mongodb::bson::deserialize_from_bson(target.get("plan").cloned().unwrap_or(Bson::Null))
            .map_err(|e| domain(SandboxStoreError::Corrupt(e.to_string())))?;
    desired.validate().map_err(domain)?;
    // The preparation worker can still have a prior release as its desired
    // plan. Use independently captured authority for a fresh transfer.
    let release = store.released_runtime();
    let machine_release = release.machine.as_deref();
    let agent_release = (!release.agent.is_empty()).then_some(release.agent.as_str());
    let released = if machine {
        machine_release
    } else {
        agent_release
    };
    if desired.machine() != machine
        || (machine && released.is_none())
        || released.is_some_and(|version| version != desired.warm.runtime_version)
    {
        return Ok(ClaimOutcome::Miss("miss_released_runtime_mismatch"));
    }
    // A target written by a process with an earlier home renderer names homes
    // whose replay the runtime would refuse. Provision normally until this
    // process's preparation worker replaces that target.
    if !desired.renders_current_home_for(store.prepared_guidance) {
        return Ok(ClaimOutcome::Miss("miss_prepared_home_rendering"));
    }
    let database = store.client.database(&store.sandboxes.namespace().db);
    let Some(operation)=database.collection::<crate::store::agent_lifecycle_operations::LifecycleRecord>(crate::store::agent_lifecycle_operations::COLLECTION)
        .find_one(doc!{"_id":operation_id,"owner":sandbox.owner.as_str(),"status":{"$in":["queued","running"]}})
        .session(&mut *session).await.map_err(AdmissionError::Driver)? else{return Ok(ClaimOutcome::Miss("miss_operation_unavailable"))};
    let admitted_agent_image = (!machine)
        .then(|| {
            operation.input.resolved_image.as_deref().or_else(|| {
                operation
                    .repository_access_pin
                    .as_ref()
                    .map(|pin| pin.runtime_image.as_str())
            })
        })
        .flatten();
    if admitted_agent_image.is_some_and(|image| image != desired.warm.runtime_version.as_str()) {
        return Ok(ClaimOutcome::Miss("miss_released_runtime_mismatch"));
    }
    if !operation.input.behavior.uses_repository_profile()
        || operation.input.request.machine_included != machine
        || (machine
            && operation.admitted_machine_image() != Some(desired.warm.runtime_version.as_str()))
        || operation.input.request.workspace_id.is_some()
        || operation.input.request.sandbox_id.is_some()
        || operation.sandbox_id.is_some()
        || operation.agent_id.is_some()
    {
        return Ok(ClaimOutcome::Miss("miss_ineligible_request"));
    }
    let agent = crate::agent_lifecycle::validation::agent_content_for(
        &crate::agent_lifecycle::guidance::profile_with_instructions(
            operation.input.request.profile.clone().unwrap_or_default(),
            operation.input.managed_agent_instructions.as_deref(),
        ),
        operation.input.behavior,
    )
    .map_err(|e| domain(SandboxStoreError::Corrupt(e.to_string())))?;
    let [reference] = sandbox.profile.content.workspace_profiles.as_slice() else {
        return Ok(ClaimOutcome::Miss("miss_workspace_reference"));
    };
    let Some(workspace) = database
        .collection::<mongodb::bson::Document>(
            crate::store::sandbox_mongo::WORKSPACE_PROFILE_REVISIONS,
        )
        .find_one(
            doc! {"profile_id":reference.id.as_str(),"revision":i64::from(reference.revision)},
        )
        .session(&mut *session)
        .await
        .map_err(AdmissionError::Driver)?
    else {
        return Ok(ClaimOutcome::Miss("miss_workspace_profile_missing"));
    };
    let revision = crate::store::workspace_profiles::read_revision(&workspace)
        .map_err(|e| domain(SandboxStoreError::Corrupt(e.to_string())))?;
    let workspace = WorkspaceProfileSnapshot::from(&revision);
    if !desired.matches(
        &sandbox.profile,
        &workspace,
        &agent,
        &sandbox.credential.reaches,
    ) {
        return Ok(ClaimOutcome::Miss("miss_profile_mismatch"));
    }
    let (candidate, mut record) = match ready_candidate(store, &desired, at, session).await? {
        Candidate::Ready(candidate) => *candidate,
        Candidate::Unavailable(outcome) => return Ok(outcome),
    };
    // Serialize with target changes/retirement. A stale selected pool cannot be consumed.
    store
        .native_prepared
        .update_one(doc! {"_id":target_id}, doc! {"$inc":{"fence":1_i64}})
        .session(&mut *session)
        .await
        .map_err(AdmissionError::Driver)?;
    // A machine or repository-qualified lifecycle receipt already admitted its
    // exact image. A plain prepared transfer makes the first durable choice here.
    if !machine && admitted_agent_image.is_none() {
        store
            .fence_released_admission(
                &release,
                layer2_core::released_runtime::ReleasedLane::Agent,
                session,
            )
            .await
            .map_err(domain)?;
    }
    let authorized_version = admitted_agent_image
        .or(operation.input.resolved_image.as_deref())
        .or(released)
        .unwrap_or(desired.warm.runtime_version.as_str());
    let ownership = Ownership {
        owner: sandbox.owner.clone(),
        operation_id: operation_id.clone(),
        sandbox: sandbox.profile.clone(),
        workspace,
        agent_content: agent,
        agent: None,
    };
    // Reuse the domain's guarded ownership transfer with its immutable preparation
    // snapshot, then retain the caller's actual private profile on the owned row.
    let mut projected = sandbox.clone();
    projected.profile = record.plan.warm.profile.clone();
    record
        .payload
        .claim(&mut projected, authorized_version, at)
        .map_err(domain)?;
    projected.profile = ownership.sandbox.clone();
    projected.work.prepared_installation_digest = record.payload.installed_request_sha256.clone();
    projected
        .validate()
        .map_err(|e| domain(SandboxStoreError::Corrupt(e.to_string())))?;
    record.ownership = Some(ownership);
    let mut replacement = document(&record).map_err(domain)?;
    super::workspace_proof::retain(&mut replacement, &candidate, &record).map_err(domain)?;
    let result=store.native_prepared.replace_one(doc!{"_id":record.payload.id.as_str(),"state":"ready","revision":candidate.get("revision").cloned(),"lease_until":{"$lte":at}},replacement)
        .session(&mut *session).await.map_err(AdmissionError::Driver)?;
    if result.matched_count != 1 {
        return Err(domain(SandboxStoreError::Conflict));
    }
    *sandbox = projected;
    Ok(ClaimOutcome::Claimed)
}

enum Candidate {
    Ready(Box<(Document, Record)>),
    Unavailable(ClaimOutcome),
}

async fn ready_candidate(
    store: &MongoSandboxStore,
    desired: &NativePreparedPlan,
    observed_at: &str,
    session: &mut mongodb::ClientSession,
) -> Result<Candidate, AdmissionError> {
    let now = layer2_core::seconds_from_rfc3339(observed_at)
        .ok_or_else(|| domain(SandboxStoreError::Conflict))?;
    // Each class has a cap of two. Check both before declaring a busy miss:
    // one health probe must not hide another exact, available reservation.
    let channel = if desired.machine() {
        Bson::Boolean(true)
    } else {
        doc! {"$ne":true}.into()
    };
    let mut cursor = store
        .native_prepared
        .find(doc! {"kind":"reservation","state":"ready","machine":channel})
        .sort(doc! {"_id":1})
        .limit(2)
        .session(&mut *session)
        .await
        .map_err(AdmissionError::Driver)?;
    let candidates = cursor
        .stream(&mut *session)
        .try_collect::<Vec<_>>()
        .await
        .map_err(AdmissionError::Driver)?;
    let mut reason = "miss_no_ready_capacity";
    let mut busy = false;
    for candidate in candidates {
        let record = read(&candidate).map_err(domain)?;
        if record.plan != *desired {
            reason = "miss_reservation_plan_mismatch";
            continue;
        }
        let updated = layer2_core::seconds_from_rfc3339(&record.payload.updated_at)
            .ok_or_else(|| domain(SandboxStoreError::Conflict))?;
        let created = layer2_core::seconds_from_rfc3339(&record.payload.created_at)
            .ok_or_else(|| domain(SandboxStoreError::Conflict))?;
        if updated > now || now.saturating_sub(updated) > 45 {
            reason = "miss_stale_ready_proof";
            continue;
        }
        if now.saturating_sub(created) >= super::planning::MAX_AGE_SECONDS {
            reason = "miss_expired_reservation";
            continue;
        }
        let until = candidate
            .get_str("lease_until")
            .ok()
            .and_then(layer2_core::seconds_from_rfc3339)
            .ok_or_else(|| domain(super::model::corrupt("prepared lease timestamp is invalid")))?;
        if until > now {
            busy = true;
            continue;
        }
        return Ok(Candidate::Ready(Box::new((candidate, record))));
    }
    Ok(Candidate::Unavailable(if busy {
        ClaimOutcome::Busy
    } else {
        ClaimOutcome::Miss(reason)
    }))
}

fn domain(error: SandboxStoreError) -> AdmissionError {
    AdmissionError::Domain(error)
}

fn corrupt(error: impl std::fmt::Display) -> AdmissionError {
    domain(SandboxStoreError::Corrupt(error.to_string()))
}
