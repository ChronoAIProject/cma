//! Committed Op 1A consumptions handed to the lane's PreparedBuffer worker.
//!
//! A prepared hit consumes a Ready reservation only when the admission that
//! claimed it commits. That edge, not a cold miss, failed commit or replay,
//! is handed on with its own identity so the worker that refills the lane
//! picks up each consumption it was woken for.
use std::sync::{Arc, OnceLock};

use layer2_core::warm_pool::WarmPoolLane;

use cma_core_store::process_evidence::{process, Stamp};

/// How the admission learned that its prepared hit committed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PreparedCommit {
    /// The admission transaction's own commit was acknowledged.
    Confirmed,
    /// An unacknowledged commit was positively reconciled as this creation.
    Reconciled,
}

impl PreparedCommit {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Confirmed => "confirmed",
            Self::Reconciled => "reconciled",
        }
    }
}

/// One committed ready-to-claimed consumption of a prepared reservation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PreparedConsumption {
    pub operation_id: String,
    /// The consumed reservation. A prepared hit keeps its ID as the Sandbox ID.
    pub reservation_id: String,
    pub sandbox_id: String,
    pub lane: WarmPoolLane,
    pub commit: PreparedCommit,
}

/// The process that observed a consumption commit, and when.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WakeOrigin {
    pub pod: String,
    pub pod_uid: String,
    pub incarnation: String,
    pub committed_at_ms: i64,
    /// The committing process's monotonic clock. A receipt that crossed
    /// processes carries none: another process's clock is not comparable.
    pub committed_mono_ns: Option<u64>,
    /// The member that relayed the receipt here, when it crossed processes.
    pub relayed_by: Option<String>,
}

/// A consumption with the wake that carries it to the lane worker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PreparedWake {
    pub consumption: PreparedConsumption,
    pub wake_id: String,
    pub origin: WakeOrigin,
    /// Relay attempts this process made for the receipt in its current window.
    pub relay_attempts: u32,
    /// After a full window of unaccepted attempts, when this process may
    /// offer the receipt again. Local bookkeeping; never on the wire.
    pub relay_retry_at: Option<tokio::time::Instant>,
}

impl PreparedWake {
    /// A receipt for a commit this process observed now.
    pub(crate) fn new(consumption: PreparedConsumption) -> Self {
        let at = Stamp::now();
        let identity = process();
        Self {
            consumption,
            wake_id: uuid::Uuid::new_v4().to_string(),
            origin: WakeOrigin {
                pod: identity.pod.clone(),
                pod_uid: identity.pod_uid().to_owned(),
                incarnation: identity.incarnation.clone(),
                committed_at_ms: at.at_ms,
                committed_mono_ns: Some(at.mono_ns),
                relayed_by: None,
            },
            relay_attempts: 0,
            relay_retry_at: None,
        }
    }

    /// The committed consumption; `handoff` names how its wake was routed.
    pub(crate) fn log_committed(&self, handoff: &'static str) {
        let consumption = &self.consumption;
        tracing::info!(
            operation_id = %consumption.operation_id,
            reservation_id = %consumption.reservation_id,
            sandbox_id = %consumption.sandbox_id,
            lane = %consumption.lane.as_str(),
            lane_bucket = consumption.lane.shard_id(),
            wake_id = %self.wake_id,
            commit = %consumption.commit.as_str(),
            handoff = %handoff,
            pod = %self.origin.pod,
            pod_uid = %self.origin.pod_uid,
            incarnation = %self.origin.incarnation,
            event_at_ms = self.origin.committed_at_ms,
            event_mono_ns = self.origin.committed_mono_ns,
            "wpv2_prepared_op1a_committed"
        );
    }

    /// The lane's verified owner picked this consumption up for a refill pass.
    /// Only a receipt picked up by the process that committed it measures its
    /// delay on one monotonic clock; any other pickup is cross-process.
    pub(crate) fn log_pickup(&self, at: Stamp) {
        let identity = process();
        let consumption = &self.consumption;
        let same_process = self
            .origin
            .committed_mono_ns
            .filter(|_| self.origin.incarnation == identity.incarnation);
        let observation = if same_process.is_some() {
            "same_process"
        } else {
            "cross_process"
        };
        tracing::info!(
            operation_id = %consumption.operation_id,
            reservation_id = %consumption.reservation_id,
            sandbox_id = %consumption.sandbox_id,
            lane = %consumption.lane.as_str(),
            lane_bucket = consumption.lane.shard_id(),
            lane_ownership = "verified",
            wake_id = %self.wake_id,
            commit = %consumption.commit.as_str(),
            observation = %observation,
            pickup_delay_mono_ns = same_process.map(|committed| at.mono_ns.saturating_sub(committed)),
            // Two processes' wall clocks: context only, never the latency measurement.
            cross_process_wall_delay_ms = same_process
                .is_none()
                .then(|| at.at_ms.saturating_sub(self.origin.committed_at_ms)),
            origin_pod = %self.origin.pod,
            origin_pod_uid = %self.origin.pod_uid,
            origin_incarnation = %self.origin.incarnation,
            origin_committed_at_ms = self.origin.committed_at_ms,
            relayed_by = self.origin.relayed_by.as_deref(),
            pod = %identity.pod,
            pod_uid = %identity.pod_uid(),
            incarnation = %identity.incarnation,
            event_at_ms = at.at_ms,
            event_mono_ns = at.mono_ns,
            "wpv2_prepared_worker_pickup"
        );
    }
}

/// Routes each committed consumption to its lane worker.
pub(crate) trait PreparedConsumptionSink: Send + Sync {
    fn committed(&self, consumption: PreparedConsumption);
}

/// The store's hand-off point, connected once the relay exists.
#[derive(Default)]
pub(crate) struct PreparedConsumptions(OnceLock<Arc<dyn PreparedConsumptionSink>>);

impl PreparedConsumptions {
    /// Connect the sink; a second connection is refused.
    pub(crate) fn connect(&self, sink: Arc<dyn PreparedConsumptionSink>) -> bool {
        self.0.set(sink).is_ok()
    }

    pub(crate) fn committed(&self, consumption: PreparedConsumption) {
        match self.0.get() {
            Some(sink) => sink.committed(consumption),
            // No PreparedBuffer worker runs here; the commit is still recorded.
            None => PreparedWake::new(consumption).log_committed("unconnected"),
        }
    }
}
