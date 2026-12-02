//! Transfers the prepared hierarchy and first command in the parent admission.
use super::{corrupt, domain, AdmissionError, MongoSandboxStore, OperationContext};
use crate::store::native_prepared;
use crate::store::sandbox_transactions::ApplyError;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::AgentAdmission;
use layer2_core::sandbox::{
    AgentOrigin, FirstMessagePurpose, FirstMessageRecord, Sandbox, SandboxEventKind,
    SandboxStoreError, Workspace, WorkspaceOrigin, WorkspaceSource, WorkspaceStatus,
    WorkspaceWorkState,
};
use layer2_core::{DeterministicKeyTree, WorkspaceId};
use mongodb::{bson::doc, ClientSession};

impl MongoSandboxStore {
    /// Transfer the original prepared IDs in the parent admission transaction.
    /// Neither child becomes runnable before the numbered create publishes Ready.
    pub(in crate::store) async fn stage_prepared_create_children(
        &self,
        sandbox: &Sandbox,
        ctx: &OperationContext,
        at: &str,
        session: &mut ClientSession,
    ) -> Result<(), AdmissionError> {
        use crate::store::agent_admission::{
            initial_integrity::initial_integrity, input_evidence, ADMISSION_INPUT,
        };
        use crate::store::agent_lifecycle_operations::{LifecycleRecord, COLLECTION};
        let conflict = || domain(SandboxStoreError::Conflict);
        if ctx.lease.op_kind != MajorOpKind::ClaimPreparedSandbox
            || ctx.lease.op_fence != 1
            || ctx.sandbox_id != sandbox.id
        {
            return Err(conflict());
        }
        let mut record = native_prepared::adoption::claimed(self, sandbox, session)
            .await
            .map_err(domain)?
            .ok_or_else(conflict)?;
        let owned = record.ownership.as_mut().ok_or_else(conflict)?;
        let prepared = &record.payload.workspaces[0];
        let original_agent = &prepared.agents[0];
        let name = owned.workspace.content.workspace_name().map_err(corrupt)?;
        let mut workspace = Workspace {
            id: prepared.id.clone(),
            sandbox_id: sandbox.id.clone(),
            owner: sandbox.owner.clone(),
            origin: WorkspaceOrigin::SandboxProfile { index: 0 },
            profile: owned.workspace.clone(),
            name: name.clone(),
            path: format!("/home/cma/{name}"),
            source: WorkspaceSource::Empty,
            resolved_commit: prepared.resolved_commit.clone(),
            status: WorkspaceStatus::Preparing,
            work: WorkspaceWorkState::new(at.into()),
            next_worktree_number: 1,
            created_at: at.into(),
            ready_at: None,
            failed: None,
            removed_at: None,
            revision: 1,
        };
        if !prepared.is_ready()
            || !workspace.origin_matches_sandbox_profile(sandbox)
            || !matches!(
                workspace.profile.content.location,
                layer2_core::profiles::WorkspaceLocation::Directory { .. }
            )
        {
            return Err(conflict());
        }
        workspace.work.execution = Some(record.payload.plan.execution);
        workspace
            .validate_for_admission(sandbox, sandbox.status)
            .map_err(corrupt)?;
        let operation = self
            .client
            .database(&self.sandboxes.namespace().db)
            .collection::<LifecycleRecord>(COLLECTION)
            .find_one(doc! {"_id": &owned.operation_id, "owner": sandbox.owner.as_str()})
            .session(&mut *session)
            .await
            .map_err(AdmissionError::Driver)?
            .ok_or_else(conflict)?;
        let origin = AgentOrigin::Lifecycle {
            operation_id: owned.operation_id.clone(),
        };
        let digest = layer2_core::profiles::content_digest(&origin).map_err(corrupt)?;
        let creation_key = format!("lifecycle:{digest}");
        let task = operation.input.request.initial_message.as_ref();
        let first_message = task
            .or(operation.input.setup_message.as_ref())
            .map(|text| -> Result<FirstMessageRecord, AdmissionError> {
                let mut first = FirstMessageRecord::new(creation_key.clone(), text.clone(), at)
                    .map_err(corrupt)?;
                first.purpose = Some(if task.is_some() {
                    FirstMessagePurpose::Task
                } else {
                    FirstMessagePurpose::Setup
                });
                first.desktop = operation.input.request.desktop;
                Ok(first)
            })
            .transpose()?;
        let admission = AgentAdmission {
            binding: None,
            created_by: operation.input.actor.clone(),
            owner: sandbox.owner.clone(),
            workspace_id: workspace.id.clone(),
            agent_id: original_agent.id.clone(),
            worktree_id: original_agent.worktree_id.clone(),
            profile: record.payload.plan.workspaces[0].agents[0].clone(),
            capabilities: crate::sandbox::runtime_capabilities(
                layer3_adapter::RuntimeContract::V4.capabilities(),
            ),
            title: (!matches!(
                operation.input.request.title_mode,
                Some(layer1_public::rest::AgentLifecycleTitleMode::Automatic)
            ))
            .then_some(operation.input.request.name),
            first_message,
            origin,
            creation_key,
            event_at: at.into(),
        };
        let mut ready_view = workspace.clone();
        ready_view.status = WorkspaceStatus::Ready;
        let mut creation = admission.materialize(&ready_view).map_err(domain)?;
        creation.agent.work.resolved_skills = original_agent.skills.clone();
        creation.agent.work.warm_conversation_id = original_agent.conversation_id.clone();
        creation.agent.work.settle(at.into());
        workspace.next_worktree_number = 2;
        let mut workspace_row =
            crate::store::workspaces::workspace_document(&workspace).map_err(domain)?;
        let mut worktree_row =
            crate::store::worktrees::worktree_document(&creation.worktree).map_err(domain)?;
        let workspace_lease = ActiveOpLease::successor(
            None,
            ctx.keys()
                .supervisor_operation_key("prepared-workspace")
                .to_string(),
            MajorOpKind::CreateWorkspace,
            ctx.lease.owner_member.clone(),
            mongodb::bson::DateTime::now().timestamp_millis(),
        )
        .ok_or_else(conflict)?;
        let lease = mongodb::bson::serialize_to_document(&workspace_lease).map_err(corrupt)?;
        workspace_row.insert("op_lease", lease.clone());
        worktree_row.insert("op_lease", lease);
        self.workspaces
            .insert_one(workspace_row)
            .session(&mut *session)
            .await
            .map_err(AdmissionError::Driver)?;
        self.worktrees
            .insert_one(worktree_row)
            .session(&mut *session)
            .await
            .map_err(AdmissionError::Driver)?;

        let mut agent_doc =
            crate::store::agents::agent_document(&creation.agent).map_err(domain)?;
        crate::store::agents::insert_startup_lease(&creation.agent, &mut agent_doc)
            .map_err(domain)?;
        let integrity = initial_integrity(&creation).map_err(domain)?;
        agent_doc.insert(ADMISSION_INPUT, input_evidence(&admission).map_err(domain)?);
        agent_doc.insert("agent_log_integrity_v1", integrity.integrity);
        self.agents
            .insert_one(agent_doc)
            .session(&mut *session)
            .await
            .map_err(AdmissionError::Driver)?;
        self.agent_log
            .clone_with_type::<mongodb::bson::RawDocumentBuf>()
            .insert_one(&integrity.documents[0])
            .session(&mut *session)
            .await
            .map_err(AdmissionError::Driver)?;
        crate::store::trigger_first_messages::attach(
            self,
            None,
            &admission,
            &mut creation.agent,
            Some(1),
            session,
        )
        .await
        .map_err(|error| match error {
            crate::store::agent_admission::ApplyError::Domain(error) => domain(error),
            crate::store::agent_admission::ApplyError::Driver(error) => {
                AdmissionError::Driver(error)
            }
            crate::store::agent_admission::ApplyError::AgentDuplicate => conflict(),
        })?;
        let startup_command = creation
            .agent
            .conversation
            .first_message
            .as_ref()
            .and_then(|first| first.common_binding.as_ref())
            .map(|binding| binding.receipt());
        if startup_command.is_none() && admission.first_message.is_some() {
            return Err(conflict());
        }
        self.seal_create_startup(&admission, &creation.agent, startup_command, session)
            .await?;
        owned.agent = Some(admission.profile);
        let previous = record.payload.revision;
        record.payload.revision = previous.checked_add(1).ok_or_else(conflict)?;
        let update = self.native_prepared.update_one(
            doc! {"_id": sandbox.id.as_str(), "state": "claimed", "revision": native_prepared::signed(previous, "prepared revision").map_err(corrupt)?},
            doc! {"$set": {"record": crate::store::sandbox_mongo::record_bson(&record).map_err(corrupt)?,
                "revision": native_prepared::signed(record.payload.revision, "prepared revision").map_err(corrupt)?}},
        ).session(session).await.map_err(AdmissionError::Driver)?;
        if update.matched_count != 1 {
            return Err(conflict());
        }
        Ok(())
    }

    async fn seal_create_startup(
        &self,
        admission: &AgentAdmission,
        agent: &layer2_core::sandbox::Agent,
        command: Option<&layer2_core::sandbox::agent_io::AdmissionReceipt>,
        session: &mut ClientSession,
    ) -> Result<(), AdmissionError> {
        use crate::store::agent_admission::input_evidence;
        use crate::store::sandbox_mongo::record_bson;
        use cma_am_mongo_primitives::guarded::{GuardedWriteError, TransitionOutcome};
        let op_id = crate::store::agents::startup_operation_id(
            &admission.origin,
            &admission.owner,
            &admission.creation_key,
        );
        let mut hold = None;
        if let Some(command) = command {
            let key = format!("command:{}", command.envelope.command_id);
            let row = self
                .model_budget
                .find_one(doc! {"_id": &key})
                .session(&mut *session)
                .await
                .map_err(AdmissionError::Driver)?;
            if let Some(row) = row {
                let reservation = row.get_document("record").map_err(corrupt)?;
                if reservation.get_str("agent_id").ok() != Some(agent.id.as_str())
                    || reservation.get_str("owner").ok() != Some(agent.owner.as_str())
                    || reservation.get_document("reservation").is_err()
                {
                    return Err(domain(SandboxStoreError::Conflict));
                }
                hold = Some(key);
            }
        }
        let fields = doc! {
            "startup_command": record_bson(&command).map_err(corrupt)?,
            "startup_command_hold": record_bson(&hold).map_err(corrupt)?,
            "startup_first_input": input_evidence(admission).map_err(domain)?,
            "startup_command_origin": {"op_id": &op_id, "originating_fence": 1_i64},
        };
        let update = cma_am_mongo_primitives::guarded::transition_with_fence_where(
            &self.agents,
            session,
            agent.id.as_str(),
            1,
            "starting",
            doc! {"op_lease.op_id": &op_id, "startup_command": {"$exists": false}},
            doc! {"$set": fields},
        )
        .await
        .map_err(|error| match error {
            GuardedWriteError::Mongo(error) => AdmissionError::Driver(error),
            GuardedWriteError::Invalid(message) => corrupt(message),
        })?;
        if update != TransitionOutcome::Applied {
            return Err(domain(SandboxStoreError::Conflict));
        }
        Ok(())
    }
}

const ADDITIONAL_WORKSPACES: &str = "op_create_additional_workspaces";

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct AdditionalWorkspace {
    index: u16,
    id: WorkspaceId,
    profile: layer2_core::profiles::WorkspaceProfileSnapshot,
}

pub(super) async fn pin_additional_workspaces(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    admission: &layer2_core::sandbox::store::SandboxAdmission,
    ctx: &OperationContext,
    parent: &mut mongodb::bson::Document,
) -> Result<(), AdmissionError> {
    let references = &admission.sandbox.profile.content.workspace_profiles;
    if references.len() <= 1 {
        return Ok(());
    }
    let database = store.client.database(&store.sandboxes.namespace().db);
    let revisions = database.collection::<mongodb::bson::Document>(
        crate::store::sandbox_mongo::WORKSPACE_PROFILE_REVISIONS,
    );
    let mut workspaces = Vec::with_capacity(references.len() - 1);
    for (index, reference) in references.iter().enumerate().skip(1) {
        let row = revisions
            .find_one(doc! {
                "profile_id": reference.id.as_str(), "revision": i64::from(reference.revision),
            })
            .session(&mut *session)
            .await
            .map_err(AdmissionError::Driver)?
            .ok_or_else(|| domain(SandboxStoreError::Conflict))?;
        let revision = crate::store::workspace_profiles::read_revision(&row).map_err(corrupt)?;
        if revision.profile_id != reference.id || revision.revision != reference.revision {
            return Err(domain(SandboxStoreError::Conflict));
        }
        revision.content.validate().map_err(corrupt)?;
        let index = u16::try_from(index).map_err(corrupt)?;
        workspaces.push(AdditionalWorkspace {
            index,
            id: ctx.keys().bootstrap_workspace_id(index),
            profile: layer2_core::profiles::WorkspaceProfileSnapshot::from(&revision),
        });
    }
    parent.insert(
        ADDITIONAL_WORKSPACES,
        mongodb::bson::serialize_to_bson(&workspaces).map_err(corrupt)?,
    );
    Ok(())
}

impl AdditionalWorkspace {
    fn pending(self, parent: &Sandbox, at: &str) -> Result<Workspace, SandboxStoreError> {
        use layer2_core::profiles::WorkspaceLocation;
        let invalid = |error: &dyn std::fmt::Display| SandboxStoreError::Corrupt(error.to_string());
        let name = self
            .profile
            .content
            .workspace_name()
            .map_err(|error| invalid(&error))?;
        let source = match &self.profile.content.location {
            WorkspaceLocation::Directory { .. } => WorkspaceSource::Empty,
            WorkspaceLocation::GitRepository { url, reference } => WorkspaceSource::GitRepository {
                url: url.clone(),
                reference: reference.clone(),
            },
            WorkspaceLocation::RepositorySnapshot { url, reference, .. } => {
                WorkspaceSource::RepositorySnapshot {
                    url: url.clone(),
                    reference: reference.clone(),
                    source_commit: None,
                }
            }
            WorkspaceLocation::PublicRepositorySnapshot { .. } => {
                return Err(SandboxStoreError::InvalidTransaction(
                    "public repository source requires the default Workspace",
                ))
            }
        };
        let mut work = WorkspaceWorkState::new(at.to_owned());
        work.execution = parent.work.execution;
        let workspace = Workspace {
            id: self.id,
            sandbox_id: parent.id.clone(),
            owner: parent.owner.clone(),
            origin: WorkspaceOrigin::SandboxProfile { index: self.index },
            profile: self.profile,
            path: format!("/home/cma/{name}"),
            name,
            source,
            resolved_commit: None,
            status: WorkspaceStatus::Preparing,
            work,
            next_worktree_number: 1,
            created_at: at.to_owned(),
            ready_at: None,
            failed: None,
            removed_at: None,
            revision: 1,
        };
        workspace
            .validate_for_admission(parent, layer2_core::sandbox::SandboxStatus::Provisioning)
            .map_err(|error| invalid(&error))?;
        Ok(workspace)
    }
}

fn matches_additional_workspace_id(
    id: &WorkspaceId,
    keys: &DeterministicKeyTree,
    index: u16,
) -> bool {
    if id == &keys.bootstrap_workspace_id(index) {
        return true;
    }
    // Existing reservations keep their original full-width identity on replay.
    let original = keys.supervisor_operation_key(&format!("profile-workspace-{index}"));
    id.as_str() == format!("wks_{original}")
}

/// Publish discoverable numbered Workspace operations with the Active parent.
/// This hands preparation to the Workspace worker under the original profile order.
pub(crate) async fn publish_additional_workspaces(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    stored: &mongodb::bson::Document,
    parent: &Sandbox,
    ctx: &OperationContext,
    at: &str,
) -> Result<
    Vec<layer2_core::sandbox::SandboxEventKind>,
    crate::store::sandbox_transactions::ApplyError,
> {
    let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
    let workspaces: Vec<AdditionalWorkspace> = stored
        .get(ADDITIONAL_WORKSPACES)
        .cloned()
        .map(mongodb::bson::deserialize_from_bson)
        .transpose()
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?
        .unwrap_or_default();
    let references = parent.profile.content.workspace_profiles.iter().skip(1);
    if references.len() != workspaces.len() {
        return Err(conflict());
    }
    let mut events = Vec::with_capacity(workspaces.len());
    let keys = ctx.keys();
    for (offset, (reservation, reference)) in workspaces.into_iter().zip(references).enumerate() {
        let index = offset + 1;
        if usize::from(reservation.index) != index
            || !matches_additional_workspace_id(&reservation.id, &keys, reservation.index)
            || reservation.profile.id != reference.id
            || reservation.profile.revision != reference.revision
        {
            return Err(conflict());
        }
        let workspace = reservation
            .pending(parent, at)
            .map_err(ApplyError::Domain)?;
        let mut row =
            crate::store::workspaces::workspace_document(&workspace).map_err(ApplyError::Domain)?;
        let admitted_at = mongodb::bson::DateTime::parse_rfc3339_str(at)
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?
            .timestamp_millis();
        let mut lease = ActiveOpLease::successor(
            None,
            format!("workspace:{}:create", workspace.id),
            MajorOpKind::CreateWorkspace,
            "workspace-admission".into(),
            admitted_at,
        )
        .ok_or_else(conflict)?;
        // The Workspace worker claims this operation after the parent commits.
        lease.lease_until_ms = admitted_at;
        row.insert(
            "op_lease",
            mongodb::bson::serialize_to_document(&lease).map_err(|error| {
                ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string()))
            })?,
        );
        store
            .workspaces
            .insert_one(row)
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        events.push(SandboxEventKind::WorkspaceCreated {
            workspace_id: workspace.id,
        });
    }
    Ok(events)
}

impl MongoSandboxStore {
    pub(crate) async fn publish_cold_workspace(
        &self,
        session: &mut ClientSession,
        stored: &mongodb::bson::Document,
        workspace: &Workspace,
    ) -> Result<Vec<SandboxEventKind>, ApplyError> {
        super::require_cold_workspace_pin(stored, workspace).map_err(ApplyError::Domain)?;
        let resolved_commit = workspace
            .resolved_commit
            .clone()
            .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
        self.workspaces
            .insert_one(
                crate::store::workspaces::workspace_document(workspace)
                    .map_err(ApplyError::Domain)?,
            )
            .session(session)
            .await
            .map_err(ApplyError::Driver)?;
        Ok(vec![
            SandboxEventKind::WorkspaceCreated {
                workspace_id: workspace.id.clone(),
            },
            SandboxEventKind::WorkspaceReady {
                workspace_id: workspace.id.clone(),
                resolved_commit,
            },
        ])
    }
}

#[cfg(test)]
mod workspace_identity_tests {
    use super::*;

    #[test]
    fn additional_workspace_readback_preserves_exact_historical_identity() {
        let keys = DeterministicKeyTree::new("sandbox", "create:sandbox", 1);
        let other = DeterministicKeyTree::new("other", "create:other", 1);
        let current = keys.bootstrap_workspace_id(1);
        let original = keys.supervisor_operation_key("profile-workspace-1");
        let historical = WorkspaceId(format!("wks_{original}"));

        assert_eq!(current.as_str().len(), 64);
        for id in [current, historical] {
            assert!(matches_additional_workspace_id(&id, &keys, 1));
            assert!(!matches_additional_workspace_id(&id, &keys, 2));
            assert!(!matches_additional_workspace_id(&id, &other, 1));
        }
    }
}
