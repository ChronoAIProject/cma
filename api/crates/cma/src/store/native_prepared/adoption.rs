//! Only the exact claimed lifecycle may adopt its reserved identities/session.
use super::{document, model::Record, unavailable};
use crate::sandbox::worker::native_create::{CreateStartup, PreparedCreateLineage};
use crate::store::agent_admission::helper_error::HelperError;
use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::sandbox_transactions::ApplyError;
use cma_am_mongo_primitives::guarded::GuardedWriteError;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{AgentAdmission, AgentCreation};
use layer2_core::sandbox::{
    AgentOrigin, Sandbox, SandboxOrigin, SandboxStatus, SandboxStoreError, Workspace,
    WorkspaceOrigin, WorkspaceStatus,
};
use mongodb::{bson::doc, ClientSession};

#[path = "adoption_publication.rs"]
mod publication;

impl MongoSandboxStore {
    #[cfg(test)]
    pub(crate) async fn claimed_create_fixture(
        &self,
        mut parent: Sandbox,
        request: serde_json::Value,
    ) -> Sandbox {
        use crate::store::{
            CreateResult, LifecycleBehavior, LifecycleInput, MongoAgentLifecycleStore,
        };
        use layer2_core::resource_access::ResourceActor;

        let mut record =
            super::read(&super::tests::settled_claimed_doc_for_sandbox(&parent)).unwrap();
        let ownership = record.ownership.as_mut().unwrap();
        ownership.owner.clone_from(&parent.owner);
        let database = self.client.database(&self.sandboxes.namespace().db);
        let operations = MongoAgentLifecycleStore::open(&database).await.unwrap();
        let result = operations
            .create(
                &ownership.owner,
                "prepared-create-fixture",
                LifecycleInput {
                    behavior: LifecycleBehavior::PromptRepository,
                    managed_agent_instructions: None,
                    setup_message: Some("Use the retained workspace".into()),
                    request: serde_json::from_value(request).unwrap(),
                    resolved_image: None,
                    capacity: None,
                    sandbox_availability: Default::default(),
                    capabilities: Vec::new(),
                    actor: Some(ResourceActor::Human {
                        subject: ownership.owner.clone(),
                    }),
                },
            )
            .await
            .unwrap();
        let CreateResult::Created(operation_id) = result else {
            panic!("fixture requires a new lifecycle operation");
        };
        ownership.operation_id = operation_id;
        ownership.agent = Some(record.payload.plan.workspaces[0].agents[0].clone());
        parent.id = record.payload.id.clone();
        parent.origin = SandboxOrigin::Lifecycle {
            operation_id: ownership.operation_id.clone(),
        };
        parent.profile = ownership.sandbox.clone();
        parent.runtime = record.payload.runtime.clone();
        parent.lifecycle.home = record.payload.home.clone();
        parent.lifecycle.runtime_generation_high_water = 1;
        parent.credential.reaches = record.payload.plan.reaches.clone();
        parent.work.execution = Some(record.payload.plan.execution);
        parent.work.prepared_installation_digest = record.payload.installed_request_sha256.clone();
        self.native_prepared
            .insert_one(document(&record).unwrap())
            .await
            .unwrap();
        parent
    }

    /// Qualify the ownership receipt before preparing any owned Agent resources.
    pub(crate) async fn read_owned_prepared_create(
        &self,
        parent: &Sandbox,
    ) -> Result<Option<PreparedCreateLineage>, SandboxStoreError> {
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        claimed(self, parent, &mut session)
            .await?
            .map(prepared_create_lineage)
            .transpose()
    }

    pub(crate) async fn read_rollback_startup(
        &self,
        parent: &Sandbox,
    ) -> Result<CreateStartup, SandboxStoreError> {
        let mut session = self
            .client
            .start_session()
            .snapshot(true)
            .await
            .map_err(unavailable)?;
        let pending = claimed(self, parent, &mut session)
            .await?
            .ok_or(SandboxStoreError::Conflict)?;
        let reserved = &pending.payload.workspaces[0];
        let member = &reserved.agents[0];
        let row = self
            .agents
            .find_one(doc! {"_id": member.id.as_str()})
            .session(&mut session)
            .await
            .map_err(unavailable)?
            .ok_or(SandboxStoreError::Conflict)?;
        let agent = crate::store::agents::read_agent(&row)?;
        if agent.sandbox_id != parent.id
            || agent.owner != parent.owner
            || agent.workspace_id != reserved.id
            || agent.worktree_id != member.worktree_id
            || pending
                .ownership
                .as_ref()
                .and_then(|owned| owned.agent.as_ref())
                != Some(&agent.profile)
        {
            return Err(SandboxStoreError::Conflict);
        }
        let corrupt =
            |error: mongodb::bson::error::Error| SandboxStoreError::Corrupt(error.to_string());
        let lease = mongodb::bson::deserialize_from_document(
            row.get_document("op_lease")
                .map_err(|_| SandboxStoreError::Conflict)?
                .clone(),
        )
        .map_err(corrupt)?;
        let startup = crate::store::agent_log_segments::admission::first_message::command_witness(
            self,
            &row,
            &agent,
            &mut session,
        )
        .await
        .map_err(|error| match create_guarded_error(error) {
            ApplyError::Domain(error) => error,
            ApplyError::Driver(error) => unavailable(error),
        })?;
        if startup.pending != startup.receipt.is_some() {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(CreateStartup {
            agent,
            lease,
            receipt: startup.receipt,
            hold: startup.hold,
        })
    }
}

fn prepared_create_lineage(record: Record) -> Result<PreparedCreateLineage, SandboxStoreError> {
    let owned = record.ownership.ok_or(SandboxStoreError::Conflict)?;
    Ok(PreparedCreateLineage {
        reserved: record.payload,
        ownership_operation: owned.operation_id,
        workspace_profile: owned.workspace,
        agent_profile: owned.agent.ok_or(SandboxStoreError::Conflict)?,
    })
}

fn create_corrupt(error: impl std::fmt::Display) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string()))
}

fn create_guarded_error(error: GuardedWriteError) -> ApplyError {
    match error {
        GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
        GuardedWriteError::Invalid(message) => create_corrupt(message),
    }
}

pub(in crate::store) async fn completed_installation_digest(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
) -> Result<Option<String>, SandboxStoreError> {
    if sandbox.status != SandboxStatus::Provisioning
        || sandbox.operation_lease().is_none_or(|lease| {
            lease.op_kind != layer2_core::sandbox::lifecycle::MajorOpKind::ClaimPreparedSandbox
                || lease.phase != layer2_core::sandbox::lifecycle::OpExecPhase::Executing
        })
        || !matches!(sandbox.origin, SandboxOrigin::Lifecycle { .. })
        || !sandbox.credential.source.is_managed()
        || sandbox.credential.key_generation != 0
        || sandbox.credential.delivered
        || sandbox.credential.current.is_some()
        || sandbox.credential.pending.is_some()
        || !sandbox.credential.revoke_debt.is_empty()
        || !sandbox.credential.service_grants.is_empty()
        || sandbox.credential.service_scope.is_some()
        || sandbox
            .lifecycle
            .home
            .as_ref()
            .is_none_or(|home| home.native_pool.is_none())
    {
        return Ok(None);
    }
    let mut session = store.client.start_session().await.map_err(unavailable)?;
    let Some(record) = claimed(store, sandbox, &mut session).await? else {
        return Ok(None);
    };
    let mut reaches = sandbox.credential.reaches.clone();
    reaches.sort();
    reaches.dedup();
    if sandbox.work.execution != Some(record.payload.plan.execution)
        || reaches != record.payload.plan.reaches
    {
        return Ok(None);
    }
    Ok(record.payload.installed_request_sha256)
}

pub(super) async fn claimed(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    session: &mut ClientSession,
) -> Result<Option<Record>, SandboxStoreError> {
    claimed_transaction(store, sandbox, session)
        .await
        .map_err(|error| error.into_store_error(unavailable))
}

pub(super) async fn claimed_transaction(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    session: &mut ClientSession,
) -> Result<Option<Record>, HelperError> {
    Ok(claimed_with_workspace_fence(store, sandbox, session)
        .await?
        .map(|(record, _)| record))
}

async fn claimed_with_workspace_fence(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    session: &mut ClientSession,
) -> Result<Option<(Record, Option<u64>)>, HelperError> {
    let Some(value) = store
        .native_prepared
        .find_one(doc! {"_id":sandbox.id.as_str(),"state":"claimed"})
        .session(session)
        .await
        .map_err(HelperError::Driver)?
    else {
        return Ok(None);
    };
    let (record, proof) = super::read_with_workspace_proof(&value)?;
    let owned = record
        .ownership
        .as_ref()
        .ok_or_else(|| super::model::corrupt("claimed ownership missing"))?;
    if sandbox.origin
        != (SandboxOrigin::Lifecycle {
            operation_id: owned.operation_id.clone(),
        })
        || sandbox.owner != owned.owner
        || sandbox.profile != owned.sandbox
        || !same_runtime(&record, sandbox)
        || sandbox.lifecycle.home.as_ref() != record.payload.home.as_ref()
    {
        return Ok(None);
    }
    let workspace_fence = proof.and_then(|proof| proof.initialization_fence());
    Ok(Some((record, workspace_fence)))
}

pub(super) fn same_runtime(record: &Record, sandbox: &Sandbox) -> bool {
    record
        .payload
        .runtime
        .as_ref()
        .zip(sandbox.runtime.as_ref())
        .is_some_and(|(a, b)| {
            a.runtime_id == b.runtime_id
                && a.provision_generation == b.provision_generation
                && a.runtime_version == b.runtime_version
                && a.boot_id == b.boot_id
        })
}

pub(in crate::store) async fn completed_workspace(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    workspace: &Workspace,
) -> Result<Option<layer2_core::sandbox::store::WorkspacePreparationCompletion>, SandboxStoreError>
{
    // Coherent current ownership/lease snapshot before the worker's fresh runtime observation.
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .await
        .map_err(unavailable)?;
    let Some(parent) = store
        .sandboxes
        .find_one(doc! {"_id":sandbox.id.as_str()})
        .session(&mut session)
        .await
        .map_err(unavailable)?
    else {
        return Ok(None);
    };
    if !crate::store::work_lease_update::sandbox_matches(
        Some(&super::super::sandboxes::read_sandbox(&parent)?),
        sandbox,
    ) {
        return Ok(None);
    }
    let Some(child) = store
        .workspaces
        .find_one(doc! {"_id":workspace.id.as_str()})
        .session(&mut session)
        .await
        .map_err(unavailable)?
    else {
        return Ok(None);
    };
    if !crate::store::work_lease_update::workspace_matches(
        Some(&super::super::workspaces::read_workspace(&child)?),
        workspace,
    ) {
        return Ok(None);
    }
    let Some(record) = claimed(store, sandbox, &mut session).await? else {
        return Ok(None);
    };
    let Some(value) = store
        .native_prepared
        .find_one(doc! {"_id":sandbox.id.as_str(),"state":"claimed"})
        .session(&mut session)
        .await
        .map_err(unavailable)?
    else {
        return Ok(None);
    };
    let Some(proof) = super::workspace_proof::read(&value, &record.payload)? else {
        return Ok(None);
    };
    workspace_completion(&record, &proof, sandbox, workspace)
}

pub(super) fn workspace_completion(
    record: &Record,
    proof: &super::NativePreparedWorkspaceProof,
    sandbox: &Sandbox,
    workspace: &Workspace,
) -> Result<Option<layer2_core::sandbox::store::WorkspacePreparationCompletion>, SandboxStoreError>
{
    proof.validate(&record.payload)?;
    let owned = record
        .ownership
        .as_ref()
        .ok_or_else(|| super::model::corrupt("workspace proof ownership missing"))?;
    let Some(setup) = proof.setup.as_ref() else {
        return Ok(None);
    };
    if sandbox.origin
        != (SandboxOrigin::Lifecycle {
            operation_id: owned.operation_id.clone(),
        })
        || sandbox.owner != owned.owner
        || sandbox.profile != owned.sandbox
        || !same_runtime(record, sandbox)
        || sandbox.lifecycle.home.as_ref() != record.payload.home.as_ref()
        || workspace.origin != (WorkspaceOrigin::SandboxProfile { index: 0 })
        || workspace.owner != owned.owner
        || workspace.sandbox_id != sandbox.id
        || workspace.profile != owned.workspace
        || workspace.id != record.payload.workspaces[0].id
        || workspace.name != proof.prepare.name
        || workspace.path != proof.prepare.path
        || workspace.source != layer2_core::sandbox::WorkspaceSource::Empty
        || workspace.work.execution != Some(record.payload.plan.execution)
        || workspace.status != WorkspaceStatus::Preparing
        || workspace.work.lease.is_none()
        || workspace
            .resolved_commit
            .as_ref()
            .is_some_and(|commit| commit != &proof.prepare.resolved_commit)
        || !sandbox.credential.delivered
        || !matches!(
            sandbox.status,
            SandboxStatus::Provisioning | SandboxStatus::Active
        )
        || sandbox.operation_lease().is_none_or(|lease| {
            lease.op_kind != MajorOpKind::ClaimPreparedSandbox
                || lease.phase != OpExecPhase::Executing
                || lease.op_id != format!("create:{}", sandbox.id)
        })
        || sandbox.lifecycle.checkpoint_capture.is_some()
    {
        return Ok(None);
    }
    Ok(Some(
        layer2_core::sandbox::store::WorkspacePreparationCompletion {
            prepare: proof.prepare.clone(),
            setup: setup.clone(),
        },
    ))
}

pub(in crate::store) async fn adopt_workspace(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    candidate: &Workspace,
    session: &mut ClientSession,
) -> Result<Option<Workspace>, SandboxStoreError> {
    let Some(record) = claimed(store, sandbox, session).await? else {
        return Ok(None);
    };
    let owned = record.ownership.as_ref().expect("validated ownership");
    if candidate.origin != (WorkspaceOrigin::SandboxProfile { index: 0 })
        || candidate.profile != owned.workspace
        || candidate.owner != owned.owner
        || candidate.sandbox_id != sandbox.id
    {
        return Ok(None);
    }
    let prepared = &record.payload.workspaces[0];
    if !prepared.is_ready() {
        return Err(super::model::corrupt("claimed workspace is incomplete"));
    }
    let mut next = candidate.clone();
    next.id = prepared.id.clone();
    next.work.execution = Some(record.payload.plan.execution);
    next.next_worktree_number = 2;
    Ok(Some(next))
}

pub(in crate::store) async fn adopt_agent(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    workspace: &Workspace,
    admission: &AgentAdmission,
    session: &mut ClientSession,
) -> Result<Option<AgentCreation>, SandboxStoreError> {
    let Some(mut record) = claimed(store, sandbox, session).await? else {
        return Ok(None);
    };
    let owned = record.ownership.as_mut().expect("validated ownership");
    let prepared = &record.payload.workspaces[0];
    let agent = &prepared.agents[0];
    if admission.origin
        != (AgentOrigin::Lifecycle {
            operation_id: owned.operation_id.clone(),
        })
        || admission.owner != owned.owner
        || admission.binding.is_some()
        || admission.profile.content != owned.agent_content
        || workspace.profile != owned.workspace
        || workspace.id != prepared.id
    {
        return Ok(None);
    }
    // A prepared conversation must never enter effect-free WaitForWorkspace.
    if sandbox.status != SandboxStatus::Active {
        return Err(SandboxStoreError::SandboxNotReady);
    }
    if workspace.status != WorkspaceStatus::Ready
        || prepared.resolved_commit != workspace.resolved_commit
    {
        return Err(SandboxStoreError::WorkspaceNotReady);
    }
    if owned.agent.is_some()
        || store
            .agents
            .find_one(doc! {"_id":agent.id.as_str()})
            .session(&mut *session)
            .await
            .map_err(unavailable)?
            .is_some()
    {
        return Err(SandboxStoreError::Conflict);
    }
    let mut admitted = admission.clone();
    admitted.agent_id = agent.id.clone();
    admitted.worktree_id = agent.worktree_id.clone();
    let mut slot = workspace.clone();
    slot.next_worktree_number = 1;
    let mut creation = admitted.materialize(&slot)?;
    creation.agent.work.resolved_skills = agent.skills.clone();
    creation.agent.work.warm_conversation_id = agent.conversation_id.clone();
    creation.agent.work.next_fence = 2;
    creation
        .agent
        .work
        .validate_resolved_skills(&creation.agent.profile.content.skills)
        .map_err(|e| super::model::corrupt(&e.to_string()))?;
    creation.validate_replay()?;
    owned.agent = Some(admission.profile.clone());
    let previous = record.payload.revision;
    record.payload.revision = previous.checked_add(1).ok_or(SandboxStoreError::Conflict)?;
    record.payload.updated_at = admission.event_at.clone();
    let mut fields = document(&record)?;
    fields.remove("_id");
    // Preserve optional validated envelope evidence through Agent ownership publication.
    let result=store.native_prepared.update_one(doc!{"_id":record.payload.id.as_str(),"state":"claimed","revision":super::signed(previous,"native prepared revision").map_err(SandboxStoreError::Corrupt)?},doc!{"$set":fields})
        .session(session).await.map_err(unavailable)?;
    if result.matched_count != 1 {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(Some(creation))
}
