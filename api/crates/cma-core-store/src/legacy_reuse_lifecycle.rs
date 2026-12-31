//! A shared parent must stay available until allocation-owned setup settles.
//! All callers perform their transition write on the same root that reuse
//! admission/startup fences, so an absent sidecar read cannot race its insertion.
use crate::CoreStore;
use layer2_core::sandbox::{Sandbox, SandboxStatus};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

pub mod rules;

use rules::Phase;

impl From<SandboxStatus> for Phase {
    // formal: core — Delegate the original status unchanged to the proved phase projection. | legacy_reuse_lifecycle::rules::phase_from_status
    fn from(status: SandboxStatus) -> Self {
        rules::phase_from_status(status)
    }
}

// formal: core — BSON output projects the checked exact Sandbox and unfinished reuse filter. | legacy_reuse_lifecycle::rules::pending_filter
pub fn reuse_filter(sandbox_id: &str) -> Document {
    let plan = rules::pending_filter(sandbox_id);
    doc! {
        "record.placement.target.sandbox_id": plan.sandbox_id,
        "channel_reuse": {"$exists": plan.requires_reuse_marker},
        "channel_reuse.phase": {"$ne": plan.excluded_phase},
    }
}

impl CoreStore {
    // formal: blocked — Look for unfinished reuse only when an active Sandbox stops. | MongoDB ClientSession and Sandbox aggregates | Decided by legacy_reuse_lifecycle::rules::requires_pending_check. | unanswered_reads::reuse_is_read_only_when_an_active_sandbox_stops
    pub async fn legacy_reuse_blocks_quiescence(
        &self,
        current: &Sandbox,
        next: &Sandbox,
        session: &mut ClientSession,
    ) -> Result<bool, mongodb::error::Error> {
        if !rules::requires_pending_check(
            rules::phase_from_status(current.status),
            rules::phase_from_status(next.status),
        ) {
            return Ok(false);
        }
        self.pending_legacy_reuse(&current.id, session).await
    }

    // formal: blocked — Find one allocation of this Sandbox whose reuse is not ready. | MongoDB driver and BSON | Decided by legacy_reuse_lifecycle::rules::pending_filter. | unanswered_reads::reuse_is_read_only_when_an_active_sandbox_stops
    pub async fn pending_legacy_reuse(
        &self,
        id: &layer2_core::SandboxId,
        session: &mut ClientSession,
    ) -> Result<bool, mongodb::error::Error> {
        let rows = self.majority_bridge_allocations();
        // An allocation merely reserved before setup may wait on a paused
        // parent and request ordinary revival. Once setup starts, even an
        // interrupted/retired allocation may hold effects needing reconciliation.
        Ok(rows
            .find_one(reuse_filter(id.as_str()))
            .projection(doc! {"_id":1})
            .session(session)
            .await?
            .is_some())
    }
}
