//! Process-local discovery checkpoints. Only a complete inventory is exposed.
use crate::error::{AdapterError, Result};
use std::{future::Future, time::Duration};
use tokio::time::Instant;

pub mod timing_policy;
use timing_policy::{inventory_child_status, ChildObservation, INVENTORY_DEADLINE_NANOS};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("inventory_cursor_spec.rs");

/// One cancellation-safe discovery step. Implementations commit successful
/// reads before awaiting more work and expose no partial deletion authority.
#[async_trait::async_trait]
pub trait InventoryCursor<T>: Send + Sync {
    async fn advance(&mut self) -> Result<Option<Vec<T>>>;
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Child {
    RouteList,
    ClaimRead,
    AttachmentRead,
}

impl Child {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_child_name_rule(self, result)))]
    pub fn name(self) -> &'static str {
        match self {
            Self::RouteList => "route_list",
            Self::ClaimRead => "claim_read",
            Self::AttachmentRead => "attachment_read",
        }
    }
}

const DEADLINE: Duration = Duration::from_nanos(INVENTORY_DEADLINE_NANOS);

// formal: blocked — Bound each original inventory child await and retain its exact result. | Tokio timeout and tracing | Observe success/error or timeout once and preserve the fixed unavailable error. | inventory_cursor::tests::child_timings_use_fixed_categories_and_count_success_failure_and_deadline
pub async fn request<T>(child: Child, work: impl Future<Output = Result<T>>) -> Result<T> {
    let mut timing = Timing {
        child,
        started: Instant::now(),
        outcome: ChildObservation::Pending,
    };
    match tokio::time::timeout(DEADLINE, work).await {
        Ok(result) => {
            timing.outcome = ChildObservation::Returned(result.is_ok());
            result
        }
        Err(_) => {
            timing.outcome = ChildObservation::TimedOut;
            Err(AdapterError::Unavailable(
                "inventory child deadline exceeded".into(),
            ))
        }
    }
}

struct Timing {
    child: Child,
    started: Instant,
    outcome: ChildObservation,
}

impl Drop for Timing {
    // formal: blocked — Record exact child timing without the caller span. | Tokio clock and tracing | Apply the checked timeout category to the observed child outcome and elapsed duration. | inventory_cursor::tests::child_timings_use_fixed_categories_and_count_success_failure_and_deadline
    fn drop(&mut self) {
        // An enclosing operation deadline can cancel at the same instant as
        // the child's timer. Report that boundary as a deadline as well.
        let elapsed = match self.outcome {
            ChildObservation::Pending => self.started.elapsed().as_nanos(),
            _ => 0,
        };
        let outcome = inventory_child_status(self.outcome, elapsed);
        tracing::info!(parent: None,
            child = self.child.name(), outcome, count = 1_u64,
            elapsed_ms = self.started.elapsed().as_millis() as u64,
            "sandbox maintenance inventory child completed"
        );
    }
}

#[cfg(test)]
#[path = "inventory_cursor_tests.rs"]
mod tests;
