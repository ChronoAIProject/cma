use layer2_core::operation_keys::DeterministicKeyTree;
use layer2_core::sandbox::agent_io::CommandRevivalAuthorization;
use layer2_core::sandbox::store::validate_command_revival_transition;
use layer2_core::sandbox::Sandbox;
use mongodb::ClientSession;

use super::*;
#[cfg(test)]
use crate::store::sandbox_mongo::start_transaction;
use crate::store::{agent_commands, resource_access};

const MARKER: &str = "last_command_revival";
const WRITE_SERIAL: &str = "command_revival_write_serial";

pub(super) struct Receipt {
    command_id: layer2_core::ids::AgentCommandId,
    marker: String,
}

impl MongoSandboxStore {
    pub(super) fn command_revival_member(
        &self,
        current: &Sandbox,
    ) -> Result<Option<String>, SandboxStoreError> {
        if current.status != layer2_core::sandbox::SandboxStatus::Paused
            || self.sandbox_admission_routing().is_none()
        {
            return Ok(None);
        }
        self.sandbox_admission_member(&current.id).map(Some)
    }
}

// formal: blocked — Read fresh standing for the authorized Sandbox payer. | Async resource snapshot and Usage standing ports | Pass the snapshot's Sandbox owner to fresh_runtime_credit and let the session gate handle any missing observation after requalification. | store::sandbox_mongo_integration_tests::command_ledger_tests::execution_tests::resource_execution::revival::credit_standing::bound_message_revive_requires_fresh_payer_standing_and_replay_skips_it
pub(super) async fn credit_preflight(
    store: &MongoSandboxStore,
    proof: &CommandRevivalAuthorization,
) -> Option<CreditPreflight> {
    store.credit_standing()?;
    let snapshot = proof.current_snapshot().await.ok()?;
    store
        .fresh_runtime_credit(&snapshot.lineage.sandbox.owner)
        .await
        .ok()
        .flatten()
}

pub(super) async fn fence(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    proof: Option<&CommandRevivalAuthorization>,
    candidate: &Sandbox,
    at: &str,
    event: &SandboxEventKind,
    credit: Option<&CreditPreflight>,
) -> Result<Option<Receipt>, ApplyError> {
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
    let member = store
        .command_revival_member(current)
        .map_err(ApplyError::Domain)?;
    validate_command_revival_transition(current, candidate, at, event, member)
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
    store
        .check_fresh_runtime_credit(session, current, credit)
        .await
        .map_err(ApplyError::Driver)?
        .map_err(ApplyError::Domain)?;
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
        .map_err(command_error)?;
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

pub(super) fn command_error(error: agent_commands::ApplyError) -> ApplyError {
    match error {
        agent_commands::ApplyError::Domain(error) => {
            ApplyError::Domain(agent_commands::binding::domain_error(error))
        }
        agent_commands::ApplyError::Driver(error) => ApplyError::Driver(error),
    }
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

#[cfg(test)]
impl MongoSandboxStore {
    pub(crate) async fn admit_reopen_fixture(
        &self,
        at: &str,
    ) -> (
        Sandbox,
        layer2_core::sandbox::lifecycle::ActiveOpLease,
        layer2_core::sandbox::Agent,
        layer2_core::sandbox::agent_io::AdmittedAgentCommand,
        Vec<layer3_adapter::wire::v4::RetainedDirectoryTombstone>,
    ) {
        use crate::store::sandbox_controls::atomic_pause_revive::SameImageRevive;
        use crate::store::sandbox_maintenance::mongo_integration_tests::{
            insert_agent, ready_agent,
        };
        use crate::store::sandbox_mongo_integration_tests::command_ledger_tests::{
            record, work_tests::live_request,
        };
        use layer2_core::sandbox::agent_io::AgentCommandStore;
        use layer2_core::sandbox::{AgentStatus, SandboxReviveCause};
        use layer3_adapter::wire::v4::RetainedDirectoryTombstone;

        let paused = self
            .seed_retained_paused_sandbox("sbx_retained_batch")
            .await;
        let mut agent = ready_agent(&paused, "agt_retained_batch");
        agent.status = AgentStatus::Paused;
        insert_agent(self, &agent, at).await;
        let mut tx = self.client.start_session().await.unwrap();
        start_transaction(&mut tx).await.unwrap();
        let admission = self
            .admit_same_image_revive(
                &mut tx,
                &paused,
                SameImageRevive {
                    operation_id: "fixture-reopen",
                    owner_member: "fixture-member",
                    owner_epoch: 1,
                    cause: SandboxReviveCause::ExplicitRequest,
                    at,
                    pending_followup_update: None,
                },
            )
            .await;
        let (reviving, lease) = match admission {
            Ok(admitted) => admitted,
            Err(ApplyError::Domain(error)) => panic!("retained reopen admission: {error}"),
            Err(ApplyError::Driver(error)) => panic!("retained reopen admission: {error}"),
        };
        let tombstone = RetainedDirectoryTombstone {
            home_identity: reviving
                .retained_home_recovery()
                .unwrap()
                .home_identity
                .clone(),
            incarnation_id: "wkt_retired".into(),
            path: "/home/cma/retired".into(),
        };
        let entry = mongodb::bson::serialize_to_document(&tombstone).unwrap();
        let seeded = self
            .sandboxes
            .update_one(
                doc! { "_id": reviving.id.as_str() },
                doc! { "$set": { "pending_dir_tombstones": [entry] } },
            )
            .session(&mut tx)
            .await
            .unwrap();
        assert_eq!(seeded.matched_count, 1);
        let requested = match self
            .read_retained_reopen_tombstones(&mut tx, &reviving, lease.op_fence)
            .await
        {
            Ok(entries) => entries,
            Err(ApplyError::Domain(error)) => panic!("read retained reopen tombstones: {error}"),
            Err(ApplyError::Driver(error)) => panic!("read retained reopen tombstones: {error}"),
        };
        assert_eq!(requested, [tombstone]);
        assert!(matches!(
            commit_transaction(&mut tx).await,
            CommitOutcome::Committed
        ));
        // The command arrives during Reviving and joins this exact operation.
        let request = live_request(&agent, &reviving, "first-retained-input");
        let command = record(self.reserve_command(request).await.unwrap());
        (reviving, lease, agent, command, requested)
    }

    pub(crate) async fn replace_reopen_fixture_owner(
        &self,
        sandbox: &Sandbox,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
    ) -> layer2_core::sandbox::lifecycle::ActiveOpLease {
        use cma_core_store::guarded::{preempt_with_fence, PreemptionOutcome};

        let successor = lease
            .take_over("successor-member".into(), lease.lease_until_ms)
            .unwrap();
        let mut tx = self.client.start_session().await.unwrap();
        start_transaction(&mut tx).await.unwrap();
        let replaced = preempt_with_fence(
            &self.sandboxes,
            &mut tx,
            sandbox.id.as_str(),
            mongodb::bson::serialize_to_document(&successor).unwrap(),
            doc! { "$set": { "owner_epoch": 2_i64 } },
        )
        .await
        .unwrap();
        assert_eq!(
            replaced,
            PreemptionOutcome::Applied {
                fence: successor.op_fence
            }
        );
        assert!(matches!(
            commit_transaction(&mut tx).await,
            CommitOutcome::Committed
        ));
        successor
    }
}
