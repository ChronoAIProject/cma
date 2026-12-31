//! Durable target state shared between the watch codec and the patrol.

use serde::{Deserialize, Serialize};

use crate::outbox_finality_rules::{watch_target_evidence, WatchTarget, WatchTargetEvidence};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_late_mint_state_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum LateMintTargetStatus {
    Active,
    Revoked,
    Exhausted,
}

// formal: no decision — Retained targets without a stored status begin active.
fn default_target_status() -> LateMintTargetStatus {
    LateMintTargetStatus::Active
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct LateMintWatchTargetState {
    pub mint_op_id: String,
    pub provider_identity: String,
    pub request_digest: String,
    #[cfg_attr(not(verus_keep_ghost), serde(default = "default_target_status"))]
    pub status: LateMintTargetStatus,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub observed_key_ids: Vec<String>,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub revoked_key_ids: Vec<String>,
}

impl LateMintWatchTargetState {
    // Rule — Close only when the retained status and key counts establish finality.
    #[cfg_attr(verus_keep_ghost, verus_spec(closed => ensures late_mint_target_closed_rule(self, closed)))]
    pub fn is_closed(&self) -> bool {
        matches!(self.evidence(), WatchTargetEvidence::Closed)
    }

    // Rule — Qualify the original stored target status against its exact observed and revoked key counts.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures late_mint_target_evidence_rule(self, result)))]
    pub fn evidence(&self) -> WatchTargetEvidence {
        let status = match self.status {
            LateMintTargetStatus::Active => WatchTarget::Active,
            LateMintTargetStatus::Revoked => WatchTarget::Revoked,
            LateMintTargetStatus::Exhausted => WatchTarget::Exhausted,
        };
        watch_target_evidence(
            status,
            self.observed_key_ids.len(),
            self.revoked_key_ids.len(),
        )
    }
}
