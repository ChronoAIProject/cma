use serde::{Deserialize, Serialize};

use crate::GithubProjection;

const DISPATCH_BATCH_LIMIT: usize = 16;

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
