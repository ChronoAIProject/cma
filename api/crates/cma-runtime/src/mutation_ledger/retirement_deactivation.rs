//! Held deactivation. Retained source context plus the atomic accounting state
//! provide a reproducible receipt after loss of the original commit reply.
use cma_runtime::retirement_guard::{
    empty_rescan, group_action, post_image, single_source_write, source_phase, source_row_plan,
    GroupAction, RowPlan, SourceKind, SourcePhase,
};
use rusqlite::{params, TransactionBehavior};
use sha2::Digest;

use super::{
    invalid, scan, source_check, storage_error, Auxiliary, Context, Ledger, Result, Selection,
    Sha256, SourceRow,
};

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(crate) struct DeactivationReceipt {
    pub(crate) source_sha256: String,
    pub(crate) before_sha256: String,
    pub(crate) after_sha256: String,
    pub(crate) operations: u64,
    pub(crate) authority: u64,
    pub(crate) cleanup: u64,
    pub(crate) before_revision: u64,
    pub(crate) after_revision: u64,
    pub(crate) free_pages_before: u64,
    pub(crate) free_pages_after: u64,
}

impl Ledger {
    #[cfg(test)]
    pub(crate) async fn test_retirement_storage<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut rusqlite::Connection) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        self.storage.call(work).await
    }

    /// Called only by the owned archive/exclusion coordinator. The archive stays
    /// pending throughout this operation and the source store is closed afterward.
    // formal: core — Retain the writer exclusion and archive while SQLite compares, applies and checks the ordered group action. | retirement_guard::group_action
    pub(crate) async fn deactivate_retirement(
        &self,
        selection: Selection,
        owned_exclusion_and_archive: impl Send + 'static,
    ) -> Result<DeactivationReceipt> {
        self.verify()?;
        let config = self.config.clone();
        let guard = self.guard.clone();
        self.storage.call(move |db| {
            let _guard = guard;
            let _owned_exclusion_and_archive = owned_exclusion_and_archive;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
            let current = Context::read(&tx, &config)?;
            let after_accounting = selection.after_accounting()?;
            let phase = source_phase(
                selection.context.observed_fields(),
                current.observed_fields(),
                &after_accounting,
            );
            if phase == SourcePhase::Reject {
                return Err(invalid());
            }
            let (count, digest) = scan::group(&tx, &config, &current, &selection)?;
            let action = group_action(
                phase,
                count,
                &digest,
                &selection.group_digest,
                (selection.operations, selection.authority, selection.cleanup),
            );
            if action == GroupAction::Reject {
                return Err(invalid());
            }

            // Check the whole source set before the first write, including
            // shared scope counters on a retry after a lost commit reply.
            for row in &selection.rows {
                if source_row_plan(action, row.source_kind(), false) == RowPlan::Compare
                    && !source_check::matches(&tx, row)?
                {
                    return Err(invalid());
                }
            }
            if action == GroupAction::Delete {
                for row in &selection.rows {
                    let (scope, key) = row.key();
                    let sql = match source_row_plan(action, row.source_kind(), true) {
                        RowPlan::DeleteOperation => "DELETE FROM operations WHERE scope=? AND operation_id=?",
                        RowPlan::DeleteAuthority => "DELETE FROM authority WHERE scope=? AND resource=?",
                        RowPlan::DeleteCleanup => "DELETE FROM cleanup_budget WHERE scope=? AND resource=?",
                        RowPlan::Keep => continue,
                        RowPlan::Refuse | RowPlan::Compare => return Err(invalid()),
                    };
                    let affected = tx.execute(sql, params![scope, key]).map_err(|_| storage_error())?;
                    if !single_source_write(affected) {
                        return Err(invalid());
                    }
                }
                let affected = tx.execute(
                    "UPDATE accounting SET revision=?,reserved=?,operations=?,authority=?,terminal=? WHERE singleton=1 AND revision=?",
                    params![after_accounting[0],after_accounting[1],after_accounting[2],after_accounting[3],after_accounting[4],selection.context.accounting[0]],
                ).map_err(|_| storage_error())?;
                if !single_source_write(affected) {
                    return Err(invalid());
                }
            }
            let after = Context::read(&tx, &config)?;
            if !after_matches(&selection.context, &after, &after_accounting)
                || !empty_rescan(scan::group(&tx, &config, &after, &selection)?.0)
            {
                return Err(invalid());
            }
            let receipt = DeactivationReceipt {
                source_sha256: selection.proof.source_sha256,
                before_sha256: digest_context(&selection.context),
                after_sha256: digest_context(&after),
                operations: selection.operations as u64,
                authority: selection.authority as u64,
                cleanup: selection.cleanup as u64,
                before_revision: selection.context.accounting[0] as u64,
                after_revision: after.accounting[0] as u64,
                free_pages_before: selection.context.geometry[2] as u64,
                free_pages_after: after.geometry[2] as u64,
            };
            tx.commit().map_err(|_| storage_error())?;
            Ok(receipt)
        }).await
    }
}

// formal: core — Project the immutable identity and both SQLite counter sets without substituting a page count. | retirement_guard::post_image
fn after_matches(before: &Context, after: &Context, accounting: &[i64; 5]) -> bool {
    post_image(before.observed_fields(), after.observed_fields(), accounting)
}

impl SourceRow {
    // formal: no decision — Borrow the table tag with its stored status or cleanup availability.
    pub(super) fn source_kind(&self) -> SourceKind {
        match self {
            Self::Operation { status, .. } => SourceKind::Operation(*status),
            Self::Authority { .. } => SourceKind::Authority,
            Self::Auxiliary(Auxiliary::Cleanup { available, .. }) => SourceKind::Cleanup(*available),
            Self::Auxiliary(Auxiliary::Scope { .. }) => SourceKind::Scope,
            Self::Auxiliary(Auxiliary::Process { .. }) => SourceKind::Process,
        }
    }
}

// formal: no decision — Feed the canonical context to SHA-256 and render the completed evidence hash.
fn digest_context(context: &Context) -> String {
    let mut digest = Sha256::new();
    context.hash_into(&mut digest);
    format!("{:x}", digest.finalize())
}
