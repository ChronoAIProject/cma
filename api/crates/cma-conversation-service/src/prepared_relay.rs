//! Wire receipt and timing for a prepared consumption relay.

use std::time::Duration;
use tokio::time::Instant;

use crate::prepared_wake_policy::{
    prepared_attempt, prepared_receipt_field, prepared_window_full, PreparedAttempt,
};
use crate::scheduler_pickup::queue_backoff_pending;

const RELAY_RETRY_COOLDOWN: Duration = Duration::from_secs(30);

/// The wire form of one committed consumption receipt.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreparedReceipt<L, C> {
    pub operation_id: String,
    pub reservation_id: String,
    pub sandbox_id: String,
    pub lane: L,
    pub commit: C,
    pub wake_id: String,
    pub origin_pod: String,
    pub origin_pod_uid: String,
    pub origin_incarnation: String,
    pub committed_at_ms: i64,
}

impl<L, C> PreparedReceipt<L, C> {
    /// All required receipt fields are present and within the wire text limits.
    // formal: core — Check every required source field and the optional pod UID with the same bounded text rule. | prepared_wake_policy::prepared_receipt_field
    pub fn valid_fields(&self) -> bool {
        let required = [
            &self.operation_id,
            &self.reservation_id,
            &self.sandbox_id,
            &self.wake_id,
            &self.origin_pod,
            &self.origin_incarnation,
        ];
        required
            .iter()
            .all(|field| prepared_receipt_field(field, true))
            && prepared_receipt_field(&self.origin_pod_uid, false)
    }
}

/// Select the next send attempt using the receipt's retained cooldown.
// formal: core — Read the clock only for a full window with a retained cooldown, then apply the checked attempt. | prepared_wake_policy::prepared_attempt
pub fn next_attempt(attempts: u32, retry_at: Option<Instant>) -> PreparedAttempt {
    let cooling = prepared_window_full(attempts)
        && retry_at.is_some_and(|deadline| {
            queue_backoff_pending(
                deadline
                    .checked_duration_since(Instant::now())
                    .map(|time| time.as_nanos()),
            )
        });
    prepared_attempt(attempts, cooling)
}

/// A full unaccepted window starts one cooldown and keeps any existing deadline.
// formal: core — Start a cooldown only at the checked window bound and only without an existing deadline. | prepared_wake_policy::prepared_window_full
pub fn retry_deadline(attempts: u32, retry_at: Option<Instant>) -> Option<Instant> {
    if prepared_window_full(attempts) && retry_at.is_none() {
        Some(Instant::now() + RELAY_RETRY_COOLDOWN)
    } else {
        retry_at
    }
}
