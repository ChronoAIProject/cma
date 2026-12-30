//! Bounded metadata transport: callbacks never format records or write to a sink.
use super::{summary, Command};
use cma_kit_mongo::diagnostics::DiagnosticWriter;
#[cfg(test)]
use std::sync::mpsc;
use std::{
    sync::OnceLock,
    time::{Duration, Instant},
};
const CAPACITY: usize = 4096;
const INTERVAL: Duration = Duration::from_secs(10);

pub(in crate::store) enum Record {
    Detail {
        command: Command,
        event: &'static str,
        duration: Duration,
        docs: Option<u64>,
        hold_us: u64,
        deferred: bool,
    },
    Summary(summary::Row),
    Latency {
        pool: &'static str,
        operation: &'static str,
        window_ms: u64,
        count: u64,
        failures: u64,
        total_us: u64,
        max_us: u64,
        buckets: [u64; 7],
        in_use: usize,
        in_use_peak: usize,
        untracked: u64,
    },
    Circuit {
        operation: &'static str,
        reason: &'static str,
        elapsed_ms: u64,
        failed: bool,
    },
    Pool {
        pool: &'static str,
        commands: usize,
        holds: usize,
        oldest_hold_us: u64,
        untracked: u64,
    },
    #[cfg(test)]
    Barrier(mpsc::Sender<()>),
}
struct Envelope {
    record: Record,
    dispatch: tracing::Dispatch,
    queued_at: Instant,
}
static WRITER: OnceLock<Option<DiagnosticWriter<Envelope>>> = OnceLock::new();

pub(in crate::store) fn initialize() -> bool {
    WRITER
        .get_or_init(|| {
            let dispatch = tracing::dispatcher::get_default(Clone::clone);
            DiagnosticWriter::spawn(
                "mongo-diagnostic-writer",
                CAPACITY,
                INTERVAL,
                |envelope: Envelope| {
                    tracing::dispatcher::with_default(&envelope.dispatch, || {
                        envelope
                            .record
                            .write(super::micros(envelope.queued_at.elapsed()))
                    });
                },
                move |dropped| {
                    tracing::dispatcher::with_default(&dispatch, || {
                        tracing::info!(target: "mongo_diagnostic_output", parent: None,
                    dropped_total = dropped, queue_capacity = CAPACITY,
                    "MongoDB diagnostic output loss");
                    });
                },
            )
            .ok()
        })
        .is_some()
}
pub(in crate::store) fn send(record: Record) {
    // Initialized before installing callbacks; no thread creation or formatting here.
    if let Some(Some(queue)) = WRITER.get() {
        let dispatch = tracing::dispatcher::get_default(Clone::clone);
        // An unsubscribed caller has no output destination. Do not register the
        // writer's callsites under NoSubscriber: tracing's single-dispatch cache
        // can otherwise suppress a later record from a scoped subscriber.
        if dispatch.is::<tracing::subscriber::NoSubscriber>() {
            return;
        }
        queue.enqueue(Envelope {
            record,
            dispatch,
            queued_at: Instant::now(),
        });
    }
}
impl Record {
    fn write(self, queue_delay_us: u64) {
        match self {
            Self::Detail {
                command,
                event,
                duration,
                docs,
                hold_us,
                deferred,
            } => command.write(event, duration, docs, hold_us, deferred, queue_delay_us),
            Self::Summary(row) => summary::write(row, queue_delay_us),
            Self::Latency {
                pool,
                operation,
                window_ms,
                count,
                failures,
                total_us,
                max_us,
                buckets,
                in_use,
                in_use_peak,
                untracked,
            } => {
                tracing::info!(target: "cma::store::mongo_latency", parent: None, queue_delay_us, pool, operation, window_ms, count, failures, total_us, max_us, buckets = ?buckets, in_use, in_use_peak, untracked, "MongoDB client latency summary");
            }
            Self::Circuit {
                operation,
                reason,
                elapsed_ms,
                failed,
            } => {
                tracing::warn!(target: "cma::store::usage_reports::budget", parent: None, queue_delay_us, operation, reason, elapsed_ms, failed, "sandbox reporting database circuit opened");
            }
            Self::Pool {
                pool,
                commands,
                holds,
                oldest_hold_us,
                untracked,
            } => {
                tracing::info!(target: "mongo_diagnostic_pool", parent: None,
                    queue_delay_us, pool, tracked_commands = commands, tracked_holds = holds,
                    oldest_tracked_hold_us = oldest_hold_us, untracked,
                    "MongoDB diagnostic heartbeat");
            }
            #[cfg(test)]
            Self::Barrier(done) => {
                let _ = done.send(());
            }
        }
    }
}
#[cfg(test)]
pub(in crate::store) fn flush() {
    let (done, received) = mpsc::channel();
    let Some(queue) = WRITER.get().and_then(Option::as_ref) else {
        return;
    };
    assert!(queue.enqueue(Envelope {
        record: Record::Barrier(done),
        dispatch: tracing::dispatcher::get_default(Clone::clone),
        queued_at: Instant::now(),
    }));
    received.recv_timeout(Duration::from_secs(5)).unwrap();
}
