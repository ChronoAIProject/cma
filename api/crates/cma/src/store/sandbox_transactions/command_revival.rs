use layer2_core::operation_keys::DeterministicKeyTree;
use layer2_core::sandbox::agent_io::CommandRevivalAuthorization;
use layer2_core::sandbox::store::{validate_command_revival_transition, SandboxStore};
use layer2_core::sandbox::Sandbox;
use mongodb::ClientSession;

use super::*;
use crate::store::{agent_commands, resource_access};

const MARKER: &str = "last_command_revival";
const WRITE_SERIAL: &str = "command_revival_write_serial";

pub(super) struct Receipt {
    command_id: layer2_core::ids::AgentCommandId,
    marker: String,
}

pub(super) async fn fence(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    revival: (
        Option<&CommandRevivalAuthorization>,
        Option<&layer3_adapter::ReleasedRuntime>,
    ),
    candidate: &Sandbox,
    at: &str,
    event: &SandboxEventKind,
) -> Result<Option<Receipt>, ApplyError> {
    let (proof, release) = revival;
    let Some(proof) = proof else { return Ok(None) };
    proof.require_current().map_err(|_| conflict())?;
    store
        .bindings
        .conversation_authority(proof.binding_authority(), session)
        .await?;
    let snapshot = resource_access::read_execution_snapshot(store, &proof.target(), session)
        .await
        .map_err(|error| match error {
            resource_access::ReadError::Driver(error) => ApplyError::Driver(error),
            resource_access::ReadError::Domain(_) => conflict(),
        })?;
    proof.validate_snapshot(&snapshot).map_err(|_| conflict())?;
    let current = &snapshot.lineage.sandbox;
    let selected = release.and_then(|release| store.managed_runtime_for_release(current, release));
    if let (Some(release), Some((lane, _))) = (release, selected) {
        store
            .fence_released_admission(release, lane, session)
            .await
            .map_err(ApplyError::Domain)?;
    }
    let target = selected.map(|(_, target)| target);
    validate_command_revival_transition(current, candidate, at, event, target)
        .map_err(ApplyError::Domain)?;
    let command_id = proof.command().receipt.envelope.command_id.clone();
    let document = store
        .agent_commands
        .find_one(doc! { "_id": command_id.as_str() })
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or_else(conflict)?;
    let command = agent_commands::read_command(&document)
        .map_err(|error| ApplyError::Domain(agent_commands::binding::domain_error(error)))?;
    proof.require_command(&command).map_err(|_| conflict())?;
    let resources = proof.authorization_audits().map_err(|_| conflict())?;
    let audit = layer2_core::sandbox::agent_io::CommandAuthorizationAudit::new(
        &command,
        layer2_core::sandbox::agent_io::CommandAuthorizationEffect::Revival {
            sandbox_revision: candidate.revision,
        },
        resources,
    )
    .map_err(|error| ApplyError::Domain(agent_commands::binding::domain_error(error)))?;
    agent_commands::audit::append(store, &audit, session)
        .await
        .map_err(|error| match error {
            agent_commands::ApplyError::Domain(error) => {
                ApplyError::Domain(agent_commands::binding::domain_error(error))
            }
            agent_commands::ApplyError::Driver(error) => ApplyError::Driver(error),
        })?;
    // Keep uncertain-commit reconciliation stable across transaction retries.
    // The serial increment guarantees a write conflict with competing claims.
    let marker = DeterministicKeyTree::new(
        candidate.id.as_str(),
        command_id.as_str(),
        candidate.revision,
    )
    .supervisor_operation_key("command_revival.mongo_receipt")
    .to_string();
    let receipt = Receipt { command_id, marker };
    let result = store.agent_commands.update_one(
        doc! { "_id": receipt.command_id.as_str(), "revision": signed(command.revision, "command revision").map_err(|_| conflict())? },
        doc! { "$set": { MARKER: &receipt.marker }, "$inc": { WRITE_SERIAL: 1_i64 } },
    ).session(session).await.map_err(ApplyError::Driver)?;
    if result.matched_count != 1 || result.modified_count != 1 {
        return Err(conflict());
    }
    Ok(Some(receipt))
}

pub(super) fn require_current(transaction: &SandboxTransaction) -> Result<(), SandboxStoreError> {
    if let SandboxTransaction::SaveSandboxAndAppend {
        command_revival: Some(proof),
        ..
    } = transaction
    {
        proof
            .require_current()
            .map_err(|_| SandboxStoreError::Conflict)?;
    }
    Ok(())
}

pub(super) async fn matches(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    receipt: Option<&Receipt>,
) -> Result<bool, SandboxStoreError> {
    let Some(receipt) = receipt else {
        return Ok(true);
    };
    // Reconciliation observes committed evidence even after authority expires.
    // It cannot use a different command's identical parent/event as our receipt.
    let found = store
        .agent_commands
        .find_one(doc! { "_id": receipt.command_id.as_str(), MARKER: &receipt.marker })
        .projection(doc! { "_id": 1 })
        .read_concern(ReadConcern::snapshot())
        .session(session)
        .await
        .map_err(|_| {
            SandboxStoreError::Unavailable("command revival reconciliation is unavailable".into())
        })?;
    Ok(found.is_some())
}

fn conflict() -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Conflict)
}

impl MongoSandboxStore {
    pub(in crate::store) async fn read_retained_reopen_tombstones(
        &self,
        session: &mut ClientSession,
        sandbox: &Sandbox,
        op_fence: u64,
    ) -> Result<Vec<layer3_adapter::wire::v4::RetainedDirectoryTombstone>, ApplyError> {
        let parent = crate::store::workspace_removal::TombstoneParent { sandbox, op_fence };
        let entries = self
            .read_dir_tombstones(session, &parent)
            .await
            .map_err(tombstone_error)?;
        Ok(entries
            .into_iter()
            .map(
                |entry| layer3_adapter::wire::v4::RetainedDirectoryTombstone {
                    home_identity: entry.home_identity,
                    incarnation_id: entry.incarnation_id,
                    path: entry.path,
                },
            )
            .collect())
    }

    pub(in crate::store) async fn clear_retained_reopen_tombstones(
        &self,
        session: &mut ClientSession,
        sandbox: &Sandbox,
        op_fence: u64,
        acknowledged: &[layer3_adapter::wire::v4::RetainedDirectoryTombstone],
    ) -> Result<(), ApplyError> {
        use crate::store::workspace_removal::{DirTombstone, TombstoneParent};

        let parent = TombstoneParent { sandbox, op_fence };
        let acknowledged = acknowledged
            .iter()
            .map(|entry| DirTombstone {
                home_identity: entry.home_identity.clone(),
                incarnation_id: entry.incarnation_id.clone(),
                path: entry.path.clone(),
            })
            .collect::<Vec<_>>();
        self.clear_dir_tombstones(session, &parent, &acknowledged)
            .await
            .map_err(tombstone_error)
    }
}

fn tombstone_error(error: crate::store::workspace_admission::ApplyError) -> ApplyError {
    use crate::store::workspace_admission::ApplyError as WorkspaceError;

    match error {
        WorkspaceError::Domain(error) => ApplyError::Domain(error),
        WorkspaceError::Driver(error) | WorkspaceError::Retry(error) => ApplyError::Driver(error),
    }
}
