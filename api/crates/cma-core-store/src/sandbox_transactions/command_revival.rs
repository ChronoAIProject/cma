//! Revive a paused Sandbox for a waiting command, under the proof of that command.
//!
//! Bindings, resource access, audits and the command queue belong to other
//! owners. They are passed as functions and run in the same session at their
//! original place.

use super::command_revival_rules::{
    revival_is_confirmed, revival_needs_member, revival_proof_holds, revival_receipt_is_left,
};
use super::sandbox_save::{CheckCredit, SandboxSave};
use super::{conflict, ApplyError};
use crate::agent_commands::{self, records};
use crate::workspace_admission_retry::ApplyError as WorkspaceError;
use crate::workspace_directory_tombstones::DirTombstone;
use crate::CoreStore;
use cma_kit_mongo::signed;
use futures_util::future::BoxFuture;
use layer2_core::ids::AgentCommandId;
use layer2_core::operation_keys::DeterministicKeyTree;
use layer2_core::resource_access::ResourceAccessSnapshot;
use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, CommandAuthorizationAudit, CommandAuthorizationEffect,
    CommandLedgerError, CommandRevivalAuthorization,
};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::{
    validate_command_revival_transition, SandboxStoreError, SandboxTransaction,
};
use layer2_core::sandbox::Sandbox;
use layer2_core::SandboxId;
use layer3_adapter::wire::v4::RetainedDirectoryTombstone;
use mongodb::bson::{doc, Document};
use mongodb::options::ReadConcern;
use mongodb::ClientSession;

const MARKER: &str = "last_command_revival";
const WRITE_SERIAL: &str = "command_revival_write_serial";

type Step<'a, T> = BoxFuture<'a, Result<T, ApplyError>>;

/// What other owners do before a command revives its Sandbox.
pub struct CommandRevivalCalls<S> {
    /// Fence the binding that the proof was given for.
    pub fence_binding:
        for<'a> fn(&'a S, &'a mut ClientSession, &'a CommandRevivalAuthorization) -> Step<'a, ()>,
    /// Read the resources of the proof as this transaction sees them.
    pub read_access: for<'a> fn(
        &'a S,
        &'a mut ClientSession,
        &'a CommandRevivalAuthorization,
    ) -> Step<'a, ResourceAccessSnapshot>,
    /// Whether operations are placed on members at all.
    pub is_routed: fn(&S) -> bool,
    pub placed_member: fn(&S, &SandboxId) -> Result<String, SandboxStoreError>,
    /// A revived Sandbox starts a new runtime for its payer.
    pub check_credit: CheckCredit<S>,
    pub append_audit:
        for<'a> fn(&'a S, &'a mut ClientSession, &'a CommandAuthorizationAudit) -> Step<'a, ()>,
    pub ledger_error: fn(CommandLedgerError) -> SandboxStoreError,
}

/// What other owners do when a command revives its Sandbox.
pub struct CommandReviveStageCalls<S> {
    pub stage_revive: for<'a> fn(
        &'a S,
        &'a mut ClientSession,
        (&'a Sandbox, &'a Document),
        &'a Sandbox,
    ) -> Step<'a, ()>,
    /// Park the command behind the operation that revives its Sandbox.
    pub park_command: for<'a> fn(
        &'a S,
        &'a mut ClientSession,
        (&'a SandboxId, &'a ActiveOpLease),
        AdmittedAgentCommand,
    ) -> Step<'a, ()>,
}

/// What a stored revival left on its command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevivalReceipt {
    command_id: AgentCommandId,
    marker: String,
}

impl RevivalReceipt {
    /// Keep uncertain-commit reconciliation stable across transaction retries.
    // formal: no decision — Derive the marker from the Sandbox, its new revision and the command.
    pub fn new(candidate: &Sandbox, command_id: AgentCommandId) -> Self {
        let marker = DeterministicKeyTree::new(
            candidate.id.as_str(),
            command_id.as_str(),
            candidate.revision,
        )
        .supervisor_operation_key("command_revival.mongo_receipt")
        .to_string();
        Self { command_id, marker }
    }

    // formal: blocked — Name the command that holds exactly this receipt. | BSON | No choice here. | command_revival::a_receipt_names_its_command_and_revision
    pub fn filter(&self) -> Document {
        doc! { "_id": self.command_id.as_str(), MARKER: &self.marker }
    }

    /// The command as it was read, and the receipt to leave on it. The serial
    /// increment guarantees a write conflict with competing claims.
    // formal: blocked — Encode the revision that was read and the receipt. | BSON | No choice here. A revision without a stored form is a conflict. | command_revival::a_receipt_names_its_command_and_revision
    pub fn write(&self, read_revision: u64) -> Result<(Document, Document), ApplyError> {
        let revision = signed(read_revision, "command revision").map_err(|_| conflict())?;
        Ok((
            doc! { "_id": self.command_id.as_str(), "revision": revision },
            doc! { "$set": { MARKER: &self.marker }, "$inc": { WRITE_SERIAL: 1_i64 } },
        ))
    }
}

/// The member that a new revival of this Sandbox is placed on.
// formal: blocked — Borrow the status and ask for the placed member. | Layer 2 Sandbox aggregate | Decided by sandbox_transactions::command_revival_rules::revival_needs_member. | command_revival::only_a_paused_sandbox_needs_a_member
pub fn revival_member(
    current: &Sandbox,
    routed: bool,
    placed_member: impl FnOnce(&SandboxId) -> Result<String, SandboxStoreError>,
) -> Result<Option<String>, SandboxStoreError> {
    if !revival_needs_member(current.status, routed) {
        return Ok(None);
    }
    placed_member(&current.id).map(Some)
}

impl CoreStore {
    /// Check the proof of a command in this transaction, record its use and
    /// leave its receipt.
    // formal: blocked — Check the proof, the read access and the planned Sandbox, then the stored command. Every refusal is a conflict. | MongoDB driver and Layer 2 authorization | No choice here. The proof and the planned revival are judged by their Layer 2 owners. | command_revival::a_revival_is_checked_before_its_command_is_read
    pub async fn fence_command_revival<S: Sync>(
        &self,
        store: &S,
        session: &mut ClientSession,
        save: SandboxSave<'_>,
        calls: CommandRevivalCalls<S>,
    ) -> Result<Option<RevivalReceipt>, ApplyError> {
        let Some(proof) = save.command_revival else {
            return Ok(None);
        };
        proof.require_current().map_err(|_| conflict())?;
        (calls.fence_binding)(store, session, proof).await?;
        let snapshot = (calls.read_access)(store, session, proof).await?;
        proof.validate_snapshot(&snapshot).map_err(|_| conflict())?;
        let current = &snapshot.lineage.sandbox;
        let member = revival_member(current, (calls.is_routed)(store), |id| {
            (calls.placed_member)(store, id)
        })
        .map_err(ApplyError::Domain)?;
        validate_command_revival_transition(
            current,
            save.sandbox,
            save.event_at,
            save.event,
            member,
        )
        .map_err(ApplyError::Domain)?;
        let command = self
            .proven_command(session, proof, calls.ledger_error)
            .await?;
        (calls.check_credit)(store, session, current, save.credit).await?;
        let resources = proof.authorization_audits().map_err(|_| conflict())?;
        let audit = CommandAuthorizationAudit::new(
            &command,
            CommandAuthorizationEffect::Revival {
                sandbox_revision: save.sandbox.revision,
            },
            resources,
        )
        .map_err(|error| ApplyError::Domain((calls.ledger_error)(error)))?;
        (calls.append_audit)(store, session, &audit).await?;
        self.leave_revival_receipt(session, save.sandbox, &command)
            .await
            .map(Some)
    }

    // formal: blocked — Read the command of the proof and let the proof judge it. A missing or changed one is a conflict. | MongoDB driver and Layer 2 authorization | No choice here. The proof judges its own command. | command_revival::an_unanswered_command_is_no_revival
    async fn proven_command(
        &self,
        session: &mut ClientSession,
        proof: &CommandRevivalAuthorization,
        ledger_error: fn(CommandLedgerError) -> SandboxStoreError,
    ) -> Result<AdmittedAgentCommand, ApplyError> {
        let id = &proof.command().receipt.envelope.command_id;
        let row = self
            .command_rows()
            .find_one(doc! { "_id": id.as_str() })
            .session(session)
            .await
            .map_err(ApplyError::Driver)?
            .ok_or_else(conflict)?;
        let command =
            records::read(&row).map_err(|error| ApplyError::Domain(ledger_error(error)))?;
        proof.require_command(&command).map_err(|_| conflict())?;
        Ok(command)
    }

    // formal: blocked — Write the receipt on the command that was read. | MongoDB driver | Decided by sandbox_transactions::command_revival_rules::revival_receipt_is_left. | command_revival::an_unanswered_command_is_no_revival
    async fn leave_revival_receipt(
        &self,
        session: &mut ClientSession,
        candidate: &Sandbox,
        command: &AdmittedAgentCommand,
    ) -> Result<RevivalReceipt, ApplyError> {
        let receipt = RevivalReceipt::new(candidate, command.receipt.envelope.command_id.clone());
        let (filter, update) = receipt.write(command.revision)?;
        let written = self
            .command_rows()
            .update_one(filter, update)
            .session(session)
            .await
            .map_err(ApplyError::Driver)?;
        if !revival_receipt_is_left(written.matched_count, written.modified_count) {
            return Err(conflict());
        }
        Ok(receipt)
    }

    /// Look for the receipt of an uncertain commit in its snapshot session.
    ///
    /// Reconciliation observes committed evidence even after authority expires.
    /// It cannot use a different command's identical parent/event as our receipt.
    // formal: blocked — Look for the exact receipt when the save has one. | MongoDB driver | Decided by sandbox_transactions::command_revival_rules::revival_is_confirmed. | command_revival::a_save_without_a_command_needs_no_receipt
    pub async fn confirm_command_revival(
        &self,
        session: &mut ClientSession,
        receipt: Option<&RevivalReceipt>,
    ) -> Result<bool, SandboxStoreError> {
        let found = match receipt {
            Some(receipt) => Some(self.holds_revival_receipt(session, receipt).await?),
            None => None,
        };
        Ok(revival_is_confirmed(found))
    }

    // formal: blocked — Find the exact receipt in the snapshot of the session. | MongoDB driver | No choice here. An unanswered read is unavailable. | command_revival::a_save_without_a_command_needs_no_receipt
    async fn holds_revival_receipt(
        &self,
        session: &mut ClientSession,
        receipt: &RevivalReceipt,
    ) -> Result<bool, SandboxStoreError> {
        let found = self
            .command_rows()
            .find_one(receipt.filter())
            .projection(doc! { "_id": 1 })
            .read_concern(ReadConcern::snapshot())
            .session(session)
            .await
            .map_err(|_| {
                SandboxStoreError::Unavailable(
                    "command revival reconciliation is unavailable".into(),
                )
            })?;
        Ok(found.is_some())
    }
}

/// Stage the Revive of a command and park the command behind its lease.
// formal: blocked — Stage the revival, then park the command behind the operation that the Sandbox carries. | MongoDB driver and Layer 2 Sandbox aggregate | No choice here. A Sandbox without a running operation is a conflict. | command_revival::a_command_is_parked_behind_its_staged_revival
pub async fn stage_command_revival<S: Sync>(
    store: &S,
    session: &mut ClientSession,
    current: (&Sandbox, &Document),
    sandbox: &Sandbox,
    proof: &CommandRevivalAuthorization,
    calls: CommandReviveStageCalls<S>,
) -> Result<(), ApplyError> {
    (calls.stage_revive)(store, session, current, sandbox).await?;
    let lease = sandbox.in_flight_operation().ok_or_else(conflict)?;
    (calls.park_command)(
        store,
        session,
        (&sandbox.id, lease),
        proof.command().clone(),
    )
    .await
}

/// Require that the proof of a revival is still current at its commit.
// formal: blocked — Borrow the proof of a saved Sandbox. No other transaction carries one. | Layer 2 authorization | Decided by sandbox_transactions::command_revival_rules::revival_proof_holds. | command_revival::a_commit_needs_a_current_proof
pub fn require_current_revival(transaction: &SandboxTransaction) -> Result<(), SandboxStoreError> {
    let proof = match transaction {
        SandboxTransaction::SaveSandboxAndAppend {
            command_revival, ..
        } => command_revival.as_deref(),
        SandboxTransaction::CreateWorktreeAndAgent { .. }
        | SandboxTransaction::SaveWorkspaceAndAppend { .. } => None,
    };
    // The clock is read once, here.
    if !revival_proof_holds(proof.map(|proof| proof.require_current())) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

// formal: blocked — Keep the driver error and pass a ledger error to its translator. | MongoDB driver error | The driver error has no verified form. Each variant keeps its kind, nothing is chosen. | command_revival::errors_of_other_owners_keep_their_kind
pub fn command_error(
    error: agent_commands::ApplyError,
    ledger_error: fn(CommandLedgerError) -> SandboxStoreError,
) -> ApplyError {
    match error {
        agent_commands::ApplyError::Domain(error) => ApplyError::Domain(ledger_error(error)),
        agent_commands::ApplyError::Driver(error) => ApplyError::Driver(error),
    }
}

/// The directories that a reopened runtime must remove.
// formal: no decision — Copy the three fields of each tombstone into its wire form.
pub fn requested_tombstones(stored: Vec<DirTombstone>) -> Vec<RetainedDirectoryTombstone> {
    stored
        .into_iter()
        .map(|entry| RetainedDirectoryTombstone {
            home_identity: entry.home_identity,
            incarnation_id: entry.incarnation_id,
            path: entry.path,
        })
        .collect()
}

/// The directories that a reopened runtime has removed.
// formal: no decision — Copy the three fields of each acknowledgement into its stored form.
pub fn acknowledged_tombstones(removed: &[RetainedDirectoryTombstone]) -> Vec<DirTombstone> {
    removed
        .iter()
        .map(|entry| DirTombstone {
            home_identity: entry.home_identity.clone(),
            incarnation_id: entry.incarnation_id.clone(),
            path: entry.path.clone(),
        })
        .collect()
}

// formal: blocked — Keep the store refusal and every driver error. | MongoDB driver error | The driver error has no verified form. Each variant keeps its kind, nothing is chosen. | command_revival::errors_of_other_owners_keep_their_kind
pub fn tombstone_error(error: WorkspaceError) -> ApplyError {
    match error {
        WorkspaceError::Domain(error) => ApplyError::Domain(error),
        WorkspaceError::Driver(error) | WorkspaceError::Retry(error) => ApplyError::Driver(error),
    }
}
