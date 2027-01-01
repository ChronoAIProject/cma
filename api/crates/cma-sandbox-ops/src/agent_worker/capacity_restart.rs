//! Route retained capacity recovery after the original Store discovery.

use std::future::Future;

use layer2_core::sandbox::agent_capacity_recovery::{
    ports::{CommitOutcome, RecoveryError},
    state::{RecoveryRequest, RecoveryWork},
};

use super::{
    capacity_reconnect::reconnect_retained_capacity,
    capacity_reconnect_rules::{CapacityReconnectEvidence, ReconnectAction},
};

// formal: blocked — Read the original discovery result before issuing an accepted capacity reconnect. | Recovery Store futures | capacity_reconnect_plan forwards only the completed carrier and preserves the ordinary revision. | capacity_reconnect::raw_capacity_discovery_is_read_once_before_accepted_work
pub async fn route_retained_capacity<Read, Run, Reply>(
    read: Read,
    run_accepted: Run,
) -> Result<ReconnectAction, RecoveryError>
where
    Read: Future<Output = Result<CapacityReconnectEvidence<RecoveryRequest>, RecoveryError>>,
    Run: FnOnce(RecoveryRequest) -> Reply,
    Reply: Future<Output = Result<CommitOutcome<RecoveryWork>, RecoveryError>>,
{
    reconnect_retained_capacity(read.await?, run_accepted).await
}
