//! Apply a refusal to the exact undispatched command on the caller's transaction.

use std::future::Future;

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

/// Application effects on the parent resource and the existing budget reservation.
pub trait UnclaimedEffects: Sync {
    fn fence<'a>(
        &'a self,
        agent: &'a AgentId,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<bool, ApplyError>> + Send + 'a;

    fn release_unexecuted<'a>(
        &'a self,
        command: &'a AdmittedAgentCommand,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<(), ApplyError>> + Send + 'a;
}

// formal: core — Refuse only the original undispatched command and release its reserve after the guarded write. | MongoDB driver and persisted command codec | Check Revive custody before decoding, then apply the exact identity rule and execute the ordered plan on the supplied session. | agent_commands::unclaimed::rules::revive_owns_command | agent_commands::unclaimed::rules::retains_refusal_identity | agent_commands::unclaimed::rules::refusal_writes
pub async fn apply(
    commands: &Collection<Document>,
    effects: &impl UnclaimedEffects,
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
    if revive_owns_command(
        row.get_str("status").ok(),
        row.contains_key("revive_operation"),
    ) {
        return Err(CommandLedgerError::StaleClaim.into());
    }
    let mut current = records::read(&row)?;
    if !retains_refusal_identity(
        &current.receipt,
        &expected.receipt,
        current.key_sha256.as_str(),
        expected.key_sha256.as_str(),
        PartialEq::eq,
    ) {
        return Err(CommandLedgerError::Corrupt.into());
    }
    current.reject_unclaimed(revision, code, now)?;

    for step in refusal_writes() {
        match step {
            RefusalWrite::FenceParent => {
                if !effects
                    .fence(&current.receipt.envelope.agent_id, session)
                    .await?
                {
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
            RefusalWrite::ReleaseBudget => effects.release_unexecuted(&current, session).await?,
        }
    }
    Ok(current)
}
