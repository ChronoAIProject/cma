//! Only the exact claimed lifecycle may adopt its reserved identities/session.
use super::{document, model::Record, unavailable};
use crate::sandbox::worker::native_create::{CreateStartup, PreparedCreateLineage};
use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::sandbox_transactions::ApplyError;
use cma_am_mongo_primitives::guarded::GuardedWriteError;
use cma_operation_runner::fenced_timeout::prepared_create_store_rules::prepared_owned_runtime_matches;
use cma_operation_runner::fenced_timeout::prepared_store_postimage_rules::{
    PreparedStartupSource, prepared_startup_receipt,
};
use cma_operation_runner::fenced_timeout::{
    create_workspace_prepared::{PreparedRead, prepared_transfer_read},
    create_workspace_prepared_admission::{
        PreparedAdmittedParent, PreparedAdmittedWorkspace, PreparedExecutionFields,
        PreparedReceiptAdmission, prepared_completion_opening, prepared_receipt_admission,
        prepared_snapshot_matches,
    },
};
use layer2_core::sandbox::store::{AgentAdmission, AgentCreation};
use layer2_core::sandbox::{
    AgentOrigin, Sandbox, SandboxOrigin, SandboxStatus, SandboxStoreError, Workspace,
    WorkspaceOrigin, WorkspaceStatus,
};
use mongodb::{ClientSession, bson::doc};

#[path = "adoption_claim.rs"]
mod claim;
#[path = "adoption_publication.rs"]
mod publication;
#[path = "adoption_rollback.rs"]
mod rollback;

pub(super) use claim::claimed_transaction;
use claim::claimed_with_workspace_fence;

impl MongoSandboxStore {
    #[cfg(test)]
    pub(crate) async fn claimed_create_fixture(
        &self,
        parent: Sandbox,
        request: serde_json::Value,
    ) -> Sandbox {
        self.claimed_create_fixture_with_home_scope(parent, request, None)
            .await
    }

    #[cfg(test)]
    pub(crate) async fn claimed_create_fixture_with_home_scope(
        &self,
        mut parent: Sandbox,
        request: serde_json::Value,
        scope: Option<layer3_adapter::HomeVolumeScope>,
    ) -> Sandbox {
        use crate::store::{
            CreateResult, LifecycleBehavior, LifecycleInput, MongoAgentLifecycleStore,
        };
        use layer2_core::resource_access::ResourceActor;

        let document = match scope {
            Some(scope) => super::tests::settled_claimed_doc_with_home_scope(&parent, scope),
            None => super::tests::settled_claimed_doc_for_sandbox(&parent),
        };
        let mut record = super::read(&document).unwrap();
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
        let private_profile = super::tests::private_profile::seed(
            self,
            &ownership.owner,
            "prepared-create-fixture",
            "Prepared test",
            &ownership.agent_content,
        )
        .await;
        ownership.agent = Some(private_profile);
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
        let receipt = prepared_startup_receipt(
            PreparedStartupSource::<()>::Rollback,
            startup.pending,
            startup.receipt,
        )
        .ok_or(SandboxStoreError::Conflict)?;
        Ok(CreateStartup {
            agent,
            lease,
            receipt,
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
            .is_none_or(|home| home.retained_native_claim().is_none())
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

pub(super) fn same_runtime(record: &Record, sandbox: &Sandbox) -> bool {
    prepared_owned_runtime_matches(record.payload.runtime.as_ref(), sandbox.runtime.as_ref())
}

// formal: blocked — Read the qualified parent, Workspace and claimed proof through one Mongo snapshot. | Mongo snapshot, BSON and legacy aggregate comparisons | A failed or unequal earlier observation cannot advance to a later snapshot read. | store::native_prepared::tests::workspace_proof_tests::workspace_completion_survives_health_and_claim_with_old_record_fallback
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
    let parent = store
        .sandboxes
        .find_one(doc! {"_id":sandbox.id.as_str()})
        .session(&mut session)
        .await
        .map_err(unavailable)
        .and_then(|row| {
            row.as_ref()
                .map(super::super::sandboxes::read_sandbox)
                .transpose()
        });
    let parent = parent
        .as_ref()
        .map(|row| row.as_ref())
        .map_err(Clone::clone);
    if !prepared_snapshot_matches(parent, sandbox, |actual, expected| {
        crate::store::work_lease_update::sandbox_matches(Some(actual), expected)
    })? {
        return Ok(None);
    }
    let child = store
        .workspaces
        .find_one(doc! {"_id":workspace.id.as_str()})
        .session(&mut session)
        .await
        .map_err(unavailable)
        .and_then(|row| {
            row.as_ref()
                .map(super::super::workspaces::read_workspace)
                .transpose()
        });
    let child = child.as_ref().map(|row| row.as_ref()).map_err(Clone::clone);
    if !prepared_snapshot_matches(child, workspace, |actual, expected| {
        crate::store::work_lease_update::workspace_matches(Some(actual), expected)
    })? {
        return Ok(None);
    }
    let record = match prepared_transfer_read(claimed(store, sandbox, &mut session).await) {
        PreparedRead::Continue(record) => record,
        PreparedRead::Ordinary => return Ok(None),
        PreparedRead::Error(error) => return Err(error),
    };
    let value = store
        .native_prepared
        .find_one(doc! {"_id":sandbox.id.as_str(),"state":"claimed"})
        .session(&mut session)
        .await
        .map_err(unavailable);
    let value = match prepared_transfer_read(value) {
        PreparedRead::Continue(value) => value,
        PreparedRead::Ordinary => return Ok(None),
        PreparedRead::Error(error) => return Err(error),
    };
    let proof = match prepared_transfer_read(super::workspace_proof::read(&value, &record.payload))
    {
        PreparedRead::Continue(proof) => proof,
        PreparedRead::Ordinary => return Ok(None),
        PreparedRead::Error(error) => return Err(error),
    };
    workspace_completion(&record, &proof, sandbox, workspace)
}

// formal: blocked — Transfer exact receipts only after the claimed proof and retained parent/Workspace agree. | Workspace proof, profile and Home aggregate validation | A matching first-slot Workspace keeps the same owner, Runtime and retained Home, admission, execution and proof bytes. | store::native_prepared::tests::workspace_proof_tests::workspace_completion_requires_exact_owned_admission_and_parent
pub(super) fn workspace_completion(
    record: &Record,
    proof: &super::NativePreparedWorkspaceProof,
    sandbox: &Sandbox,
    workspace: &Workspace,
) -> Result<Option<layer2_core::sandbox::store::WorkspacePreparationCompletion>, SandboxStoreError>
{
    let opening = prepared_completion_opening(
        proof.validate(&record.payload),
        record
            .ownership
            .as_ref()
            .ok_or_else(|| super::model::corrupt("workspace proof ownership missing")),
        proof.setup.as_ref(),
    )?;
    let Some((owned, setup)) = opening else {
        return Ok(None);
    };
    let execution_fields =
        |execution: layer2_core::sandbox::ProvisioningExecution| PreparedExecutionFields {
            depth: execution.clone_depth,
            command_seconds: execution.command_timeout_seconds,
            total_seconds: execution.total_timeout_seconds,
        };
    if !prepared_receipt_admission(
        PreparedAdmittedParent {
            sandbox: sandbox.id.as_str(),
            owner: sandbox.owner.as_str(),
            lifecycle_operation: match &sandbox.origin {
                SandboxOrigin::Lifecycle { operation_id } => Some(operation_id.as_str()),
                _ => None,
            },
            runtime: sandbox.runtime.as_ref(),
            delivered: sandbox.credential.delivered,
            capturing: sandbox.lifecycle.checkpoint_capture.is_some(),
            status: sandbox.status,
            operation_lease: sandbox.operation_lease(),
        },
        PreparedAdmittedWorkspace {
            profile_slot: workspace.bootstrap_profile_slot(),
            owner: workspace.owner.as_str(),
            parent: workspace.sandbox_id.as_str(),
            workspace: workspace.id.as_str(),
            name: &workspace.name,
            path: &workspace.path,
            empty: matches!(
                &workspace.source,
                layer2_core::sandbox::WorkspaceSource::Empty
            ),
            execution: workspace.work.execution.map(execution_fields),
            status: workspace.status,
            has_work_lease: workspace.work.lease.is_some(),
            resolved_commit: workspace.resolved_commit.as_deref(),
        },
        PreparedReceiptAdmission {
            owner: owned.owner.as_str(),
            lifecycle_operation: &owned.operation_id,
            runtime: record.payload.runtime.as_ref(),
            workspace: record.payload.workspaces[0].id.as_str(),
            name: &proof.prepare.name,
            path: &proof.prepare.path,
            execution: execution_fields(record.payload.plan.execution),
            commit: &proof.prepare.resolved_commit,
        },
    ) {
        return Ok(None);
    }
    let exact_profiles_and_home = prepared_snapshot_matches(
        Ok::<_, SandboxStoreError>(Some((
            &sandbox.profile,
            &workspace.profile,
            sandbox.lifecycle.home.as_ref(),
        ))),
        (
            &owned.sandbox,
            &owned.workspace,
            record.payload.home.as_ref(),
        ),
        |actual, expected| actual == expected,
    )?;
    if !exact_profiles_and_home {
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
    if candidate.origin != (WorkspaceOrigin::SandboxProfile { index: 0 })
        || candidate.sandbox_id != sandbox.id
    {
        return Ok(None);
    }
    let Some(record) = claimed(store, sandbox, session).await? else {
        return Ok(None);
    };
    let owned = record.ownership.as_ref().expect("validated ownership");
    if candidate.profile != owned.workspace || candidate.owner != owned.owner {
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
