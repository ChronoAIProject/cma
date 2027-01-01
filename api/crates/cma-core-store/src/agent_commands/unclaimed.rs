//! Apply a refusal to the exact undispatched command on the caller's transaction.

use cma_kit_mongo::signed;
use layer2_core::{
    sandbox::agent_io::{AdmittedAgentCommand, CommandFailureCode, CommandLedgerError},
    AgentId,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

use super::{queued_resource_fences::rules::matched_resource, records, ApplyError};

#[doc(hidden)]
pub mod rules;

use rules::{refusal_writes, retains_refusal_identity, revive_owns_command, RefusalWrite};

// formal: core — An admitted row that still names its Revive stays with that Revive, before any decoding. | agent_commands::unclaimed::rules::revive_owns_command
fn held_by_revive(row: &Document) -> bool {
    revive_owns_command(
        row.get_str("status").ok(),
        row.contains_key("revive_operation"),
    )
}

// formal: core — Compare the stored receipt by its own equality and the stored key by its text. | agent_commands::unclaimed::rules::retains_refusal_identity
fn is_original(current: &AdmittedAgentCommand, expected: &AdmittedAgentCommand) -> bool {
    retains_refusal_identity(
        &current.receipt,
        &expected.receipt,
        current.key_sha256.as_str(),
        expected.key_sha256.as_str(),
        PartialEq::eq,
    )
}

/// Refuse the original undispatched command on the caller's transaction.
/// `fence_parent` and `release_unexecuted` are the application's effects on
/// the parent resource and on the existing budget reservation. Both run on
/// this same session.
// formal: core — Fence the parent, write the command under its revision and only then release its reserve. | agent_commands::unclaimed::rules::refusal_writes
#[allow(clippy::too_many_arguments)]
pub async fn apply<Store: ?Sized>(
    commands: &Collection<Document>,
    store: &Store,
    fence_parent: impl AsyncFn(&Store, &AgentId, &mut ClientSession) -> Result<bool, ApplyError>,
    release_unexecuted: impl AsyncFn(
        &Store,
        &AdmittedAgentCommand,
        &mut ClientSession,
    ) -> Result<(), ApplyError>,
    expected: &AdmittedAgentCommand,
    revision: u64,
    code: CommandFailureCode,
    now: String,
    session: &mut ClientSession,
) -> Result<AdmittedAgentCommand, ApplyError> {
    let row = commands
        .find_one(doc! { "_id": expected.receipt.envelope.command_id.as_str() })
        .session(&mut *session)
        .await?
        .ok_or(CommandLedgerError::NotFound)?;
    if held_by_revive(&row) {
        return Err(CommandLedgerError::StaleClaim.into());
    }
    let mut current = records::read(&row)?;
    if !is_original(&current, expected) {
        return Err(CommandLedgerError::Corrupt.into());
    }
    current.reject_unclaimed(revision, code, now)?;

    for step in refusal_writes() {
        match step {
            RefusalWrite::FenceParent => {
                if !fence_parent(store, &current.receipt.envelope.agent_id, session).await? {
                    return Err(CommandLedgerError::StaleClaim.into());
                }
            }
            RefusalWrite::WriteCommand => {
                let mut fields = records::document(&current)?;
                fields.remove("_id");
                let revision = signed(revision, "command revision")
                    .map_err(|_| CommandLedgerError::Invalid)?;
                let changed = commands
                    .update_one(
                        doc! { "_id": current.receipt.envelope.command_id.as_str(), "revision": revision },
                        doc! { "$set": fields },
                    )
                    .session(&mut *session)
                    .await?;
                if !matched_resource(changed.matched_count) {
                    return Err(CommandLedgerError::StaleClaim.into());
                }
            }
            RefusalWrite::ReleaseBudget => release_unexecuted(store, &current, session).await?,
        }
    }
    Ok(current)
}
