//! Retained scheduling and writer custody for an offline checkpoint.

use serde::{Deserialize, Serialize};

use super::invalid;
use crate::SandboxModelError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("work_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct BackgroundCheckpointLease {
    pub holder: String,
    pub fence: u64,
    pub expires_at: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct BackgroundCheckpointWork {
    pub ready_at: String,
    pub next_fence: u64,
    pub attempts: u32,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub lease: Option<BackgroundCheckpointLease>,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(
            default,
            skip_serializing,
            rename = "step",
            deserialize_with = "read_export_marker"
        )
    )]
    _historical_marker: (),
}

// formal: no decision — Decode the legacy marker and project it to the stored unit field.
fn read_export_marker<'de, D: serde::Deserializer<'de>>(value: D) -> Result<(), D::Error> {
    #[derive(Deserialize)]
    #[serde(tag = "kind", deny_unknown_fields)]
    enum Marker {
        #[serde(rename = "run_lifecycle_operation")]
        OfflineExport,
    }
    Marker::deserialize(value).map(|_| ())
}

impl BackgroundCheckpointWork {
    /// Initialize a capture's work at the admitted time.
    // formal: no decision — Preserve the supplied time and initialize counters and empty custody.
    pub fn new(ready_at: String) -> Self {
        Self {
            ready_at,
            next_fence: 1,
            attempts: 0,
            lease: None,
            _historical_marker: (),
        }
    }

    // formal: open — Prove both retained schedule and expiry bounds.
    pub fn is_due(&self, at: &str) -> bool {
        self.ready_at.as_str() <= at
            && self
                .lease
                .as_ref()
                .is_none_or(|lease| lease.expires_at.as_str() <= at)
    }

    // formal: open — Prove holder and expiry refusal and the exact successor lease and fence.
    pub fn claim(
        &mut self,
        holder: String,
        at: &str,
        expires_at: String,
    ) -> Result<(), SandboxModelError> {
        if holder.trim().is_empty() || expires_at.as_str() <= at || !self.is_due(at) {
            return Err(invalid());
        }
        let fence = self.next_fence;
        self.next_fence = fence.checked_add(1).ok_or_else(invalid)?;
        self.lease = Some(BackgroundCheckpointLease {
            holder,
            fence,
            expires_at,
        });
        Ok(())
    }

    // formal: open — Prove checked attempt succession, schedule and released lease.
    pub fn release(&mut self, ready_at: String) -> Result<(), SandboxModelError> {
        self.attempts = self.attempts.checked_add(1).ok_or_else(invalid)?;
        self.ready_at = ready_at;
        self.lease = None;
        Ok(())
    }
}

impl PartialEq for BackgroundCheckpointWork {
    // formal: core — Compare the original schedule and writer lease. | background_checkpoint_records::work::same_background_checkpoint_work
    fn eq(&self, other: &Self) -> bool {
        same_background_checkpoint_work(self, other)
    }
}

/// Compare the exact retained schedule, counters and optional writer lease.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures background_checkpoint_work_equality_rule(left, right, equal)))]
pub fn same_background_checkpoint_work(
    left: &BackgroundCheckpointWork,
    right: &BackgroundCheckpointWork,
) -> bool {
    left.ready_at.as_str() == right.ready_at.as_str()
        && left.next_fence == right.next_fence
        && left.attempts == right.attempts
        && match (&left.lease, &right.lease) {
            (None, None) => true,
            (Some(left), Some(right)) => {
                left.holder.as_str() == right.holder.as_str()
                    && left.fence == right.fence
                    && left.expires_at.as_str() == right.expires_at.as_str()
            }
            _ => false,
        }
}
