//! A durable barrier for DDL that cannot consume the runner's lease fence.
use super::*;
use mongodb::ClientSession;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const UNSETTLED: &str = "destructive index operation is unsettled; stop its client and reconcile server effects before reviewed forward recovery";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const BARRIER: &str = "destructive_ddl";

impl<S: MigrationStep> Ledger<S> {
    // formal: blocked — Claim through the caller transaction and register the destructive recovery barrier. | migration_contract::takeover_requires_an_exact_successor_fence
    pub async fn claim_abort(&self, identity: &Identity<S>, previous_fence: i64) -> Result<Lease> {
        self.claim_inner(identity, Some(previous_fence)).await
    }

    // formal: blocked — Read and validate the destructive barrier in the supplied session if present. | migration_contract::bootstrap_accepts_only_the_namespace_exists_command_error
    pub(super) async fn abort_barrier(
        &self,
        session: Option<&mut ClientSession>,
    ) -> Result<Option<Document>> {
        let find = self.rows.find_one(doc! {"_id":BARRIER}).max_time(S::IO);
        let row = match session {
            Some(session) => find.session(session).await,
            None => find.await,
        }
        .map_err(|_| "destructive operation barrier unavailable")?;
        if let Some(row) = &row {
            validate::<S>(row)?;
        }
        Ok(row)
    }

    // formal: blocked — Write the pending barrier in the same transaction as the runner and attempt. | migration_contract::takeover_requires_an_exact_successor_fence
    pub(super) async fn register_abort(
        &self,
        lease: &Lease,
        session: &mut ClientSession,
    ) -> Result<()> {
        // The same transaction claims the runner and inserts the attempt. A
        // competing claim/finish must write that runner and cannot miss this barrier.
        self.rows
            .replace_one(
                doc! {"_id":BARRIER},
                doc! {"_id":BARRIER,"schema":1_i64,"kind":"index_abort",
                "migration":self.step.id(),"checksum":self.step.checksum(),
                "attempt":&lease.attempt,"fence":lease.fence,"state":"pending"},
            )
            .upsert(true)
            .session(session)
            .await
            .map_err(|_| "destructive operation barrier admission unavailable")?;
        Ok(())
    }

    // formal: blocked — Advance the exact pending barrier before external dispatch. | migration_contract::begin_abort_requires_exact_pending_barrier_and_one_match
    pub async fn begin_abort(&self, lease: &Lease) -> Result<()> {
        let result = self
            .rows
            .update_one(
                self.abort_filter(lease, "pending"),
                doc! {"$set":{"state":"draining"}},
            )
            .await
            .map_err(|_| UNSETTLED)?;
        rules::require_one_match(
            result.matched_count,
            "destructive operation barrier lost before dispatch",
        )
    }

    // formal: blocked — Build the original BSON filter from the exact lease, attempt and state. | migration_contract::begin_abort_requires_exact_pending_barrier_and_one_match
    pub(super) fn abort_filter(&self, lease: &Lease, state: &str) -> Document {
        doc! {"_id":BARRIER,"schema":1_i64,"kind":"index_abort",
        "migration":self.step.id(),"checksum":self.step.checksum(),
        "attempt":&lease.attempt,"fence":lease.fence,"state":state}
    }
}

// formal: blocked — Resolve the catalog entry before qualifying the BSON envelope, checksum and custody fields. | migration_contract::migration_preflight_refuses_invalid_lease_and_barrier_before_bootstrap
fn validate<S: MigrationStep>(row: &Document) -> Result<()> {
    let step = row
        .get_str("migration")
        .ok()
        .and_then(|id| find_step::<S>(id))
        .ok_or("destructive operation migration unknown")?;
    if !rules::abort_barrier_envelope_admitted(
        row.len(),
        row.get_str("_id").ok(),
        row.get_i64("schema").ok(),
        row.get_str("kind").ok(),
    ) || !matches!(
        (row.get_str("checksum"), step.checksum()),
        (Ok(supplied), expected) if rules::checksum_matches(supplied, &expected)
    ) || !rules::abort_custody_admitted(
        row.get_str("attempt")
            .ok()
            .map(|id| (id.len(), id.starts_with("attempt:"))),
        row.get_i64("fence").ok(),
        row.get_str("state").ok(),
    ) {
        return Err("destructive operation barrier checksum or shape drift");
    }
    Ok(())
}
