//! A durable hold spans source transitions. No source callback can run before
//! the retained bytes and permanent replay-refusal indexes have been verified.
use cma_runtime::retirement_rules::{
    single_write, transfer_steps, transfer_version_allowed, valid_transfer_proof, TransferStep,
};
use rusqlite::params;

use super::{
    existing, invalid, storage_error, verification, Archive, GroupProof, Receipt, SourceRecord,
};
use crate::failure::Result;

pub(crate) use cma_runtime::retirement_rules::Direction;

impl Archive {
    /// The caller owns exclusion of source writers and verifies the complete
    /// source selection. The archive's writer lock serializes compatible
    /// maintenance/runtime processes; it cannot exclude an older raw writer.
    ///
    /// Any in-process writer guard must be owned inside `move_source`: the
    /// storage job may outlive cancellation of its awaiting caller.
    /// `move_source` must make an exact, durable, idempotent source transition.
    /// A returned error leaves the group pending and refuses serving startup.
    /// Restore retains that hold and never removes permanent replay refusal.
    // formal: blocked — SQLite transactions and the source callback apply transfer_steps after the checked version and proof gates. | retirement_rules::archive_transfer_contract
    pub(crate) async fn transfer_group(
        &self,
        proof: GroupProof,
        direction: Direction,
        mut move_source: impl FnMut(&SourceRecord) -> Result<()> + Send + 'static,
    ) -> Result<Receipt> {
        self.verify()?;
        if !transfer_version_allowed(self.version) {
            return Err(invalid());
        }
        super::require_reserve(&self.path, self.anchor.as_deref())?;
        if !valid_transfer_proof(
            proof.key.as_bytes(),
            proof.source_sha256.as_bytes(),
            proof.observation_sha256.as_bytes(),
            proof.records,
        ) {
            return Err(invalid());
        }
        let config = self.config.clone();
        let result = self.storage.call(move |db| {
            let receipt = existing(db, &proof)?.ok_or_else(invalid)?;
            verification::group(db, &config, &proof, &receipt)?;
            // Commit the hold before invoking even the first source transition.
            for step in transfer_steps(direction).into_iter().flatten() {
                match step {
                    TransferStep::WriteCompletion(value) => {
                        let tx = db.transaction().map_err(|_| storage_error())?;
                        let changed = tx.execute(
                            "UPDATE retired_groups SET complete=? WHERE group_key=? AND source_sha256=?",
                            params![value, proof.key, proof.source_sha256],
                        ).map_err(|_| storage_error())?;
                        if !single_write(changed) {
                            return Err(invalid());
                        }
                        tx.commit().map_err(|_| storage_error())?;
                    }
                    TransferStep::VisitSources => {
                        verification::visit(db, &config, &proof, &receipt, &mut move_source)?;
                    }
                }
            }
            existing(db, &proof)?.ok_or_else(invalid)
        }).await?;
        self.verify()?;
        Ok(result)
    }
}
