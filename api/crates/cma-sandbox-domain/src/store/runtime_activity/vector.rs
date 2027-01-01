use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::rows::{
    activity_vector_active, activity_vector_valid, counter_slots, ActivityVectorRows,
};
use super::vector_rules::{
    valid_activity_row_metadata, ActivityRowObservation, RuntimeActivityCounter,
};
use super::{invalid, SandboxStoreError, RUNTIME_ACTIVITY_MAX_ROWS};
use cma_types::SandboxId;

/// Only allowlisted metadata contributes to this digest. It binds exact source
/// values (including absent/null/zero) without retaining prompt/session content.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeActivityRecord {
    pub id: String,
    pub metadata_sha256: String,
    pub revision: Option<u64>,
    pub last_seq: Option<u64>,
    pub counters: BTreeMap<RuntimeActivityCounter, Option<u64>>,
    pub active: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeActivityVector {
    pub sandbox_id: SandboxId,
    pub sandbox: RuntimeActivityRecord,
    pub workspaces: Vec<RuntimeActivityRecord>,
    pub agents: Vec<RuntimeActivityRecord>,
    pub command_orders: Vec<RuntimeActivityRecord>,
    pub commands: Vec<RuntimeActivityRecord>,
    pub log_heads: Vec<RuntimeActivityRecord>,
    pub log_tails: Vec<RuntimeActivityRecord>,
    /// Session keys are one-way digests, never returned raw session identifiers.
    pub desktop_leases: Vec<RuntimeActivityRecord>,
}

impl RuntimeActivityRecord {
    // formal: core — Borrow the fields and pass the retained counters in their stored order. | store::runtime_activity::rows::counter_slots
    fn observation(&self) -> ActivityRowObservation<'_> {
        let counters = self
            .counters
            .iter()
            .map(|(counter, value)| (*counter, *value))
            .collect::<Vec<_>>();
        ActivityRowObservation {
            id: &self.id,
            metadata_sha256: &self.metadata_sha256,
            revision: self.revision,
            last_seq: self.last_seq,
            active: self.active,
            counters: counter_slots(&counters),
        }
    }

    // formal: core — Pass the original row identity, revision and metadata digest. | store::runtime_activity::vector_rules::valid_activity_row_metadata
    pub fn validate(&self) -> Result<(), SandboxStoreError> {
        if !valid_activity_row_metadata(&self.id, self.revision, &self.metadata_sha256) {
            return Err(invalid());
        }
        Ok(())
    }
}

impl RuntimeActivityVector {
    // formal: no decision — Borrow every row in its stored order.
    pub(super) fn rows(&self) -> ActivityVectorRows<'_> {
        self.rows_up_to(usize::MAX)
    }

    /// One row more than a valid collection has is enough to refuse it, so a check never reads the rest.
    // formal: no decision — Borrow at most one row above the checked limit of each collection.
    pub(super) fn rows_to_check(&self) -> ActivityVectorRows<'_> {
        self.rows_up_to(RUNTIME_ACTIVITY_MAX_ROWS + 1)
    }

    // formal: no decision — Borrow the own row and the first rows of the seven collections in their stored order.
    fn rows_up_to(&self, limit: usize) -> ActivityVectorRows<'_> {
        ActivityVectorRows {
            sandbox_id: self.sandbox_id.as_str(),
            sandbox: self.sandbox.observation(),
            workspaces: observations(&self.workspaces, limit),
            agents: observations(&self.agents, limit),
            command_orders: observations(&self.command_orders, limit),
            commands: observations(&self.commands, limit),
            log_heads: observations(&self.log_heads, limit),
            log_tails: observations(&self.log_tails, limit),
            desktop_leases: observations(&self.desktop_leases, limit),
        }
    }

    // formal: core — Pass the borrowed rows and return the fixed refusal. | store::runtime_activity::rows::activity_vector_valid
    pub fn validate(&self) -> Result<(), SandboxStoreError> {
        activity_vector_valid(&self.rows_to_check())
            .then_some(())
            .ok_or_else(invalid)
    }

    // formal: core — Pass the borrowed rows. | store::runtime_activity::rows::activity_vector_active
    pub fn has_activity(&self) -> bool {
        activity_vector_active(&self.rows())
    }
}

// formal: no decision — Borrow the first rows in their stored order.
fn observations(rows: &[RuntimeActivityRecord], limit: usize) -> Vec<ActivityRowObservation<'_>> {
    rows.iter()
        .take(limit)
        .map(RuntimeActivityRecord::observation)
        .collect()
}
