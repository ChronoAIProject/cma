//! Nonblocking request telemetry admission. Budgets include batches in flight.

use crate::rules::activity_admission::{
    queue_initialization, queue_reservation_plan, QueueReservations,
};
use std::{
    io::{self, Write},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
};

use crate::rules::{count_serialized_bytes, next_reservation};
use layer2_core::{ActivityRecord, ActivityStore};
use tokio::{sync::mpsc, time::Instant};

mod metrics;
mod worker;
pub use worker::ActivityWorker;

pub const MAX_RECORDS: usize = 10_000;
pub const MAX_BYTES: usize = 16 * 1024 * 1024;

pub trait ActivitySink: Send + Sync {
    /// Drops the new record on exhaustion or shutdown; never waits for storage.
    fn try_enqueue(&self, record: ActivityRecord) -> bool;
}

pub struct ActivityQueue {
    sender: mpsc::Sender<Entry>,
    shared: Arc<Shared>,
}

struct Shared {
    accepting: AtomicBool,
    records: AtomicUsize,
    bytes: AtomicUsize,
    max_records: usize,
    max_bytes: usize,
    metrics: metrics::QueueMetrics,
}

struct Entry {
    record: ActivityRecord,
    reservation: Reservation,
}

struct Reservation {
    shared: Arc<Shared>,
    bytes: usize,
    enqueued: Instant,
    persisted: bool,
}

impl ActivityQueue {
    // formal: core — Forward the production budgets to the verified initialization plan through the Tokio constructor. | rules::activity_admission::queue_initialization
    pub fn new(store: Arc<dyn ActivityStore>) -> (Arc<Self>, ActivityWorker) {
        Self::bounded(store, MAX_RECORDS, MAX_BYTES)
    }

    // formal: core — Adapt the verified empty state and capacities through AtomicUsize, AtomicBool and tokio::sync::mpsc::channel. | rules::activity_admission::queue_initialization
    fn bounded(
        store: Arc<dyn ActivityStore>,
        max_records: usize,
        max_bytes: usize,
    ) -> (Arc<Self>, ActivityWorker) {
        let initial = queue_initialization(max_records, max_bytes);
        let (sender, receiver) = mpsc::channel(initial.record_limit);
        let shared = Arc::new(Shared {
            accepting: AtomicBool::new(initial.accepting),
            records: AtomicUsize::new(initial.records),
            bytes: AtomicUsize::new(initial.bytes),
            max_records: initial.record_limit,
            max_bytes: initial.byte_limit,
            metrics: metrics::QueueMetrics::new(),
        });
        let queue = Arc::new(Self {
            sender,
            shared: shared.clone(),
        });
        (queue, ActivityWorker::new(store, receiver, shared))
    }
}

impl ActivitySink for ActivityQueue {
    // Proof open — Prove the admission and rollback sequence around Serde sizing, atomics and Tokio try_send, including the final drop outcome after each refusal.
    fn try_enqueue(&self, record: ActivityRecord) -> bool {
        let shared = &self.shared;
        if !shared.accepting.load(Ordering::Acquire) {
            shared.metrics.drop_records(metrics::Reason::Shutdown, 1);
            return false;
        }
        // Count serialized bytes without allocating a second copy of the payload.
        let mut size = SerializedSize(0);
        if serde_json::to_writer(&mut size, &record).is_err() {
            tracing::error!("request activity could not be sized for queue admission");
            shared.metrics.drop_records(metrics::Reason::ByteBudget, 1);
            return false;
        }
        let record_reserved = reserve(&shared.records, 1, shared.max_records);
        let bytes_reserved = record_reserved && reserve(&shared.bytes, size.0, shared.max_bytes);
        match queue_reservation_plan(record_reserved, bytes_reserved) {
            QueueReservations::None => {
                shared.metrics.drop_records(metrics::Reason::QueueFull, 1);
                return false;
            }
            QueueReservations::RecordOnly => {
                shared.records.fetch_sub(1, Ordering::AcqRel);
                shared.metrics.drop_records(metrics::Reason::ByteBudget, 1);
                return false;
            }
            QueueReservations::Both => {}
        }
        shared.metrics.records.increment(1.0);
        shared.metrics.bytes.increment(size.0 as f64);
        let entry = Entry {
            record,
            reservation: Reservation {
                shared: shared.clone(),
                bytes: size.0,
                enqueued: Instant::now(),
                persisted: false,
            },
        };
        match self.sender.try_send(entry) {
            Ok(()) => true,
            Err(mpsc::error::TrySendError::Closed(_)) => false,
            Err(mpsc::error::TrySendError::Full(mut entry)) => {
                // The reservation bounds normally make channel fullness impossible.
                entry.reservation.persisted = true;
                shared.metrics.drop_records(metrics::Reason::QueueFull, 1);
                false
            }
        }
    }
}

// formal: blocked — Reserve only if the new total fits the configured bound. | atomic reservation | rules::next_reservation proves exact arithmetic and refusal. AtomicUsize::fetch_update supplies the previous total and performs the compare-and-swap retry. | activity_queue_refuses_over_budget_and_drains_in_admission_order
fn reserve(counter: &AtomicUsize, amount: usize, limit: usize) -> bool {
    counter
        .fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| {
            next_reservation(current, amount, limit)
        })
        .is_ok()
}

impl Drop for Reservation {
    // Proof open — Prove the release and drop-notification plan before invoking both atomic counters and the metrics recorder.
    fn drop(&mut self) {
        self.shared.records.fetch_sub(1, Ordering::AcqRel);
        self.shared.bytes.fetch_sub(self.bytes, Ordering::AcqRel);
        self.shared.metrics.records.decrement(1.0);
        self.shared.metrics.bytes.decrement(self.bytes as f64);
        // Also runs when the coordinator aborts a stalled write at its deadline.
        if !self.persisted {
            self.shared
                .metrics
                .drop_records(metrics::Reason::Shutdown, 1);
        }
    }
}

struct SerializedSize(usize);
impl Write for SerializedSize {
    // formal: core — Count the written slice and return its length to the serializer. | rules::count_serialized_bytes
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 = count_serialized_bytes(self.0, bytes.len());
        Ok(bytes.len())
    }
    // formal: no decision — A counter has no buffered data to flush.
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests;
