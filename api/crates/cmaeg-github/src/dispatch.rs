use serde::{Deserialize, Serialize};

use crate::GithubProjection;

const DISPATCH_BATCH_LIMIT: usize = 16;
const IGNORED_RECEIPT_RETENTION_SECONDS: i64 = 7 * 86400;
const ACTIVE_RECEIPT_RETENTION_SECONDS: i64 = 14 * 86400;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DispatchState {
    pub schema_version: u8,
    pub projection: GithubProjection,
    pub channels: Vec<DispatchChannel>,
    #[serde(default)]
    pub lease: Option<DispatchLease>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DispatchChannel {
    pub channel_id: String,
    pub record_id: String,
    pub channel_version: u64,
    pub status: String,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub admission_id: Option<String>,
    #[serde(default)]
    pub attempts: u32,
    #[serde(default)]
    pub next_attempt_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DispatchLease {
    pub owner: String,
    pub until: i64,
}

pub fn dispatch_batch(channels: &[DispatchChannel], now: i64) -> Vec<usize> {
    let mut due: Vec<_> = channels
        .iter()
        .enumerate()
        .filter(|(_, channel)| channel.status == "pending" && channel.next_attempt_at <= now)
        .map(|(index, _)| index)
        .collect();
    // Persisted retry deadlines move failed attempts behind older pending work,
    // including when recovery restarts or ticks arrive after every deadline.
    due.sort_by_key(|&index| channels[index].next_attempt_at);
    due.truncate(DISPATCH_BATCH_LIMIT);
    due
}

pub fn backoff(attempts: u32) -> i64 {
    5_i64.saturating_mul(1_i64 << attempts.min(8))
}

pub fn has_pending_dispatch(dispatch: Option<&DispatchState>) -> bool {
    dispatch.is_some_and(|dispatch| {
        dispatch
            .channels
            .iter()
            .any(|channel| channel.status == "pending")
    })
}

pub fn receipt_status_for_dispatch(channels: &[DispatchChannel], has_tasks: bool) -> &'static str {
    let terminal = channels
        .iter()
        .all(|channel| matches!(channel.status.as_str(), "dispatched" | "refused"));
    if has_tasks {
        "accepted"
    } else if terminal {
        "failed"
    } else {
        "pending"
    }
}

pub fn apply_authority_failure_to_pending(
    channels: &mut [DispatchChannel],
    now: i64,
    retryable: bool,
) {
    for channel_state in channels {
        if channel_state.status == "pending" {
            if retryable {
                channel_state.attempts = channel_state.attempts.saturating_add(1);
                channel_state.next_attempt_at = now.saturating_add(backoff(channel_state.attempts));
                channel_state.reason = Some("github_authority_unavailable".into());
            } else {
                channel_state.status = "refused".into();
                channel_state.reason = Some("github_authority_tightened_before_admission".into());
            }
        }
    }
}

pub fn receipt_retention_limit(status: Option<&str>) -> i64 {
    if status == Some("ignored") {
        IGNORED_RECEIPT_RETENTION_SECONDS
    } else {
        ACTIVE_RECEIPT_RETENTION_SECONDS
    }
}

pub fn is_receipt_retention_valid(
    received_at: i64,
    retained_until: i64,
    now: i64,
    status: Option<&str>,
) -> bool {
    let max_retention = receipt_retention_limit(status);
    retained_until > now
        && retained_until > received_at
        && retained_until.saturating_sub(received_at) <= max_retention
}

pub fn delivery_pending(value: &serde_json::Value) -> bool {
    value
        .pointer("/dispatch/channels")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|channels| {
            channels.iter().any(|channel| {
                channel.get("status").and_then(serde_json::Value::as_str) == Some("pending")
            })
        })
}

pub fn delivery_next_attempt(value: &serde_json::Value) -> Option<i64> {
    value
        .pointer("/dispatch/channels")
        .and_then(serde_json::Value::as_array)
        .and_then(|channels| {
            channels
                .iter()
                .filter(|channel| {
                    channel.get("status").and_then(serde_json::Value::as_str) == Some("pending")
                })
                .filter_map(|channel| {
                    channel
                        .get("next_attempt_at")
                        .and_then(serde_json::Value::as_i64)
                })
                .min()
        })
}
