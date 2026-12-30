use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::vector_rules::{
    activity_agent_member, activity_log_matches, activity_rows_match,
    activity_sandbox_row_matches, activity_sequence_matches, valid_activity_row_metadata, ActivityCounterValues,
    ActivityRowObservation, RuntimeActivityCounter,
};
use super::{activity_ids_ordered, activity_row_count_allowed, invalid, SandboxStoreError};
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
    // formal: blocked — BTreeMap iteration supplies the retained counters. | activity_row_equality_rule
    pub(crate) fn matches_observation(&self, other: &Self) -> bool {
        activity_rows_match(&self.observation(), &other.observation())
    }

    // formal: blocked — BTreeMap iteration supplies the retained counters. | activity_row_equality_rule
    fn observation(&self) -> ActivityRowObservation<'_> {
        let mut counters = ActivityCounterValues::default();
        for (&counter, &value) in &self.counters {
            counters[counter.index()] = Some(value);
        }
        ActivityRowObservation {
            id: &self.id,
            metadata_sha256: &self.metadata_sha256,
            revision: self.revision,
            last_seq: self.last_seq,
            active: self.active,
            counters,
        }
    }

    // formal: core — Pass the original row identity, revision and metadata digest. | activity_row_metadata_rule
    pub fn validate(&self) -> Result<(), SandboxStoreError> {
        if !valid_activity_row_metadata(&self.id, self.revision, &self.metadata_sha256) {
            return Err(invalid());
        }
        Ok(())
    }
}

impl RuntimeActivityVector {
    // formal: blocked — The row counter maps supply the exact row comparison. | store_parent_rule, activity_row_equality_rule, activity_sequence_equality_rule
    pub(crate) fn matches_observation(&self, other: &Self) -> bool {
        crate::store::store_parent_matches(self.sandbox_id.as_str(), other.sandbox_id.as_str())
            && self.sandbox.matches_observation(&other.sandbox)
            && activity_sequence_matches(&self.rows(), &other.rows(), |(left, right)| {
                activity_sequence_matches(left, right, |(left, right)| {
                    left.matches_observation(right)
                })
            })
    }

    pub fn validate(&self) -> Result<(), SandboxStoreError> {
        self.sandbox.validate()?;
        if !activity_sandbox_row_matches(
            self.sandbox_id.as_str(),
            &self.sandbox.id,
            self.sandbox.revision,
            self.sandbox.last_seq,
        )
        {
            return Err(invalid());
        }
        for rows in self.rows() {
            if !activity_row_count_allowed(rows.len())
                || rows
                    .windows(2)
                    .any(|pair| !activity_ids_ordered(pair[0].id.as_bytes(), pair[1].id.as_bytes()))
            {
                return Err(invalid());
            }
            for row in rows {
                row.validate()?;
            }
        }
        let agent_ids = self
            .agents
            .iter()
            .map(|row| row.id.as_str())
            .collect::<Vec<_>>();
        if self
            .command_orders
            .iter()
            .chain(&self.log_heads)
            .chain(&self.log_tails)
            .any(|row| !activity_agent_member(&agent_ids, &row.id))
        {
            return Err(invalid());
        }
        for agent in &self.agents {
            let logs = self
                .log_heads
                .iter()
                .chain(&self.log_tails)
                .filter(|row| crate::store::store_parent_matches(&row.id, &agent.id))
                .collect::<Vec<_>>();
            if !activity_log_matches(
                agent.revision,
                agent.last_seq,
                logs.len(),
                logs.first().map(|row| row.last_seq),
            )
            {
                return Err(invalid());
            }
        }
        Ok(())
    }

    pub fn has_activity(&self) -> bool {
        self.sandbox.active || self.rows().into_iter().flatten().any(|row| row.active)
    }

    fn rows(&self) -> [&[RuntimeActivityRecord]; 7] {
        [
            &self.workspaces,
            &self.agents,
            &self.command_orders,
            &self.commands,
            &self.log_heads,
            &self.log_tails,
            &self.desktop_leases,
        ]
    }
}
