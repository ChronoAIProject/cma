//! Only the exact claimed lifecycle may adopt its reserved identities/session.
use super::{
    document,
    model::{Ownership, Record},
    unavailable,
};
use crate::sandbox::worker::native_create::{CreateStartup, PreparedCreateLineage};
use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::sandbox_transactions::ApplyError;
use cma_am_mongo_primitives::guarded::GuardedWriteError;
use cma_pools::member_custody::{
    agent_adoption, asks_first_workspace, install_matches_plan, member_belongs,
    prepared_install_reusable, prepared_workspace_counts, reserved_agent, reserved_workspace,
    AdoptingSandbox, AgentAdoption, AgentRequest, AskingSandbox, FirstCredential, MemberAgent,
    MemberOwner, MemberRuntime, MemberWorkspace, WaitingWorkspace,
};
use layer2_core::sandbox::store::{AgentAdmission, AgentCreation};
use layer2_core::sandbox::{
    AgentOrigin, RuntimeBinding, Sandbox, SandboxOrigin, SandboxStoreError, Workspace,
    WorkspaceOrigin,
};
use mongodb::{bson::doc, ClientSession};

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
        let owned = pending.ownership.as_ref();
        if !reserved_agent(
            &MemberAgent {
                sandbox: agent.sandbox_id.as_str(),
                owner: agent.owner.as_str(),
                workspace: agent.workspace_id.as_str(),
                worktree: agent.worktree_id.as_str(),
            },
            &MemberAgent {
                sandbox: parent.id.as_str(),
                owner: parent.owner.as_str(),
                workspace: reserved.id.as_str(),
                worktree: member.worktree_id.as_str(),
            },
            owned.and_then(|owned| owned.agent.as_ref()) == Some(&agent.profile),
        ) {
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

// formal: blocked — Return the digest of a prepared install only while the Create may still reuse it. | mongodb::ClientSession and layer2_core::sandbox::Sandbox | cma_pools::member_custody decides in prepared_install_reusable before the stored install is read, and in install_matches_plan after it. | store::native_prepared::tests::installation_transfer_tests::installation_transfer_digest_requires_exact_claimed_owner_and_runtime
pub(in crate::store) async fn completed_installation_digest(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
) -> Result<Option<String>, SandboxStoreError> {
    let credential = &sandbox.credential;
    let home = sandbox.lifecycle.home.as_ref();
    if !prepared_install_reusable(
        sandbox.status,
        sandbox
            .operation_lease()
            .map(|lease| (lease.op_kind, lease.phase)),
        matches!(sandbox.origin, SandboxOrigin::Lifecycle { .. }),
        &FirstCredential {
            managed: credential.source.is_managed(),
            key_generation: credential.key_generation,
            delivered: credential.delivered,
            current: credential.current.is_some(),
            pending: credential.pending.is_some(),
            revoke_debt: !credential.revoke_debt.is_empty(),
            service_grants: !credential.service_grants.is_empty(),
            service_scope: credential.service_scope.is_some(),
        },
        home.and_then(|home| home.retained_native_claim()).is_some(),
    ) {
        return Ok(None);
    }
    let mut session = store.client.start_session().await.map_err(unavailable)?;
    let Some(record) = claimed(store, sandbox, &mut session).await? else {
        return Ok(None);
    };
    let mut reaches = sandbox.credential.reaches.clone();
    reaches.sort();
    reaches.dedup();
    let plan = &record.payload.plan;
    if !install_matches_plan(
        sandbox.work.execution == Some(plan.execution),
        reaches == plan.reaches,
    ) {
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

// formal: blocked — Compare the operation, owner, profile, runtime and Home of a member with its Sandbox. | layer2_core::sandbox::SandboxOrigin and Layer 2 equality of the profile and the Home | cma_pools::member_custody::member_belongs decides. The match names every origin, and only a lifecycle Create names an operation. | store::native_prepared::tests::workspace_proof_tests::workspace_completion_requires_exact_owned_admission_and_parent
pub(super) fn belongs_to(record: &Record, owned: &Ownership, sandbox: &Sandbox) -> bool {
    let operation = match &sandbox.origin {
        SandboxOrigin::Lifecycle { operation_id } => Some(operation_id.as_str()),
        SandboxOrigin::Manual | SandboxOrigin::Trigger { .. } => None,
    };
    member_belongs(
        &MemberOwner {
            operation: &owned.operation_id,
            owner: owned.owner.as_str(),
        },
        record.payload.runtime.as_ref().map(member_runtime),
        &AskingSandbox {
            operation,
            owner: sandbox.owner.as_str(),
            runtime: sandbox.runtime.as_ref().map(member_runtime),
        },
        sandbox.profile == owned.sandbox,
        sandbox.lifecycle.home.as_ref() == record.payload.home.as_ref(),
    )
}

// formal: no decision — Borrow the four compared fields of a runtime.
fn member_runtime(runtime: &RuntimeBinding) -> MemberRuntime<'_> {
    MemberRuntime {
        id: &runtime.runtime_id,
        generation: runtime.provision_generation,
        version: &runtime.runtime_version,
        boot: runtime.boot_id.as_deref(),
    }
}

/// The place of a Workspace in the profile of its Sandbox.
// formal: blocked — Read the place from the origin, and none from an origin without a profile. | layer2_core::sandbox::WorkspaceOrigin | The match names every origin. cma_pools::member_custody decides in prepared_workspace_counts and asks_first_workspace. | store::native_prepared::tests::workspace_proof_tests::workspace_completion_reads_every_origin_and_source
fn profile_index(origin: &WorkspaceOrigin) -> Option<u16> {
    match origin {
        WorkspaceOrigin::SandboxProfile { index } => Some(*index),
        WorkspaceOrigin::Manual
        | WorkspaceOrigin::Trigger { .. }
        | WorkspaceOrigin::Lifecycle { .. } => None,
    }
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

// formal: blocked — Use the prepared Workspace only for the stored one that the member reserved. | layer2_core::sandbox values and the Layer 2 equality of the profile, the source and the execution | cma_pools::member_custody::prepared_workspace_counts decides with the stored lease, the Sandbox ID and the place in the profile. | store::native_prepared::tests::workspace_proof_tests::workspace_completion_reads_every_origin_and_source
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
    let lease = sandbox.operation_lease();
    if !prepared_workspace_counts(
        belongs_to(record, owned, sandbox),
        &MemberWorkspace {
            id: workspace.id.as_str(),
            owner: workspace.owner.as_str(),
            sandbox: workspace.sandbox_id.as_str(),
            name: &workspace.name,
            path: &workspace.path,
        },
        &MemberWorkspace {
            id: record.payload.workspaces[0].id.as_str(),
            owner: owned.owner.as_str(),
            sandbox: sandbox.id.as_str(),
            name: &proof.prepare.name,
            path: &proof.prepare.path,
        },
        &WaitingWorkspace {
            profile_index: profile_index(&workspace.origin),
            same_profile: workspace.profile == owned.workspace,
            empty_source: workspace.source == layer2_core::sandbox::WorkspaceSource::Empty,
            same_execution: workspace.work.execution == Some(record.payload.plan.execution),
            status: workspace.status,
            leased: workspace.work.lease.is_some(),
            commit: workspace.resolved_commit.as_deref(),
        },
        &proof.prepare.resolved_commit,
        &AdoptingSandbox {
            id: sandbox.id.as_str(),
            status: sandbox.status,
            operation: lease.map(|lease| (lease.op_kind, lease.phase, lease.op_id.as_str())),
            credential_delivered: sandbox.credential.delivered,
            capture: sandbox.lifecycle.checkpoint_capture.is_some(),
        },
    ) {
        return Ok(None);
    }
    Ok(Some(
        layer2_core::sandbox::store::WorkspacePreparationCompletion {
            prepare: proof.prepare.clone(),
            setup: setup.clone(),
        },
    ))
}

// formal: blocked — Give a new Workspace the identity that the member reserved. | mongodb::ClientSession and the Layer 2 equality of the profile | cma_pools::member_custody decides in asks_first_workspace before the member is read, and in reserved_workspace after it. Another Workspace is created in the ordinary way. | store::native_prepared::tests::adoption_tests::native_prepared_adoption_waits_for_parent_and_tool_marker_requires_exact_receipt
pub(in crate::store) async fn adopt_workspace(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    candidate: &Workspace,
    session: &mut ClientSession,
) -> Result<Option<Workspace>, SandboxStoreError> {
    if !asks_first_workspace(
        profile_index(&candidate.origin),
        candidate.sandbox_id.as_str(),
        sandbox.id.as_str(),
    ) {
        return Ok(None);
    }
    let Some(record) = claimed(store, sandbox, session).await? else {
        return Ok(None);
    };
    let owned = record.ownership.as_ref().expect("validated ownership");
    if !reserved_workspace(
        candidate.profile == owned.workspace,
        candidate.owner.as_str(),
        owned.owner.as_str(),
    ) {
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

// formal: blocked — Give a new Agent the identity that the member reserved, once. | mongodb::ClientSession and the Layer 2 equality of the content and the profile | cma_pools::member_custody::agent_adoption decides. A reserved Agent that is published or stored already is a conflict. | store::native_prepared::tests::adoption_tests::native_prepared_adoption_waits_for_parent_and_tool_marker_requires_exact_receipt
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
    let operation = match &admission.origin {
        AgentOrigin::Lifecycle { operation_id } => Some(operation_id.as_str()),
        AgentOrigin::Manual
        | AgentOrigin::WorkspaceProfile { .. }
        | AgentOrigin::Trigger { .. } => None,
    };
    match agent_adoption(
        &MemberOwner {
            operation: &owned.operation_id,
            owner: owned.owner.as_str(),
        },
        prepared.id.as_str(),
        &AgentRequest {
            operation,
            owner: admission.owner.as_str(),
            bound: admission.binding.is_some(),
            same_content: admission.profile.content == owned.agent_content,
            same_workspace_profile: workspace.profile == owned.workspace,
            workspace: workspace.id.as_str(),
        },
        sandbox.status,
        workspace.status,
        (
            prepared.resolved_commit.as_deref(),
            workspace.resolved_commit.as_deref(),
        ),
    ) {
        AgentAdoption::NotReserved => return Ok(None),
        // A prepared conversation must never enter effect-free WaitForWorkspace.
        AgentAdoption::SandboxNotReady => return Err(SandboxStoreError::SandboxNotReady),
        AgentAdoption::WorkspaceNotReady => return Err(SandboxStoreError::WorkspaceNotReady),
        AgentAdoption::Adopt => {}
    }
    if owned.agent.is_some() {
        return Err(SandboxStoreError::Conflict);
    }
    let taken = store
        .agents
        .find_one(doc! {"_id":agent.id.as_str()})
        .session(&mut *session)
        .await
        .map_err(unavailable)?;
    if taken.is_some() {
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
