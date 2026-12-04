//! The injectable entry point of delivery.
//!
//! Turn runners, stream consumers and tools hand commands to a
//! [`DeliverySink`] instead of a concrete queue, so a routed scheduler can
//! replace today's engine. The trait documents the routed contract;
//! [`ShardedScheduler`], today's engine, is the only implementation.
use super::intents::{DeliveryCommand, IntentReceipt};
use crate::{ingress::launch::LaunchRequest, telemetry::names, turns::outcomes::TurnOutcome};
use futures_util::future::BoxFuture;
use std::{sync::Arc, time::Duration};
use tokio::{
    sync::{
        mpsc::{self, error::TrySendError},
        Semaphore,
    },
    time::Instant,
};
use tracing::Instrument;

const TERMINAL_RETRY_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_TERMINAL_RETRIES: usize = 64;

pub trait DeliverySink: Send + Sync {
    /// Provider streams: emits this outcome's Sync frame, then waits only on this consumer's mailbox
    /// and on its record's, owner's and the gateway's byte budgets.
    fn submit(&self, c: DeliveryCommand) -> BoxFuture<'_, Result<(), Refused>>;
    /// Tool, ingress and notice commands: never waits; emits a Sync tool-reply frame after reserving its queue slot.
    fn try_submit(&self, c: DeliveryCommand) -> Result<(), Refusal>;
    /// A turn's terminal failure: returns immediately, with bounded background retries
    /// under backpressure. Unqueued failures are logged and counted.
    fn terminal(&self, turn: Arc<LaunchRequest>, outcome: TurnOutcome);
    /// Synchronous part-cap check (§R3.1); the legacy implementation returns None.
    fn preflight(&self, c: &DeliveryCommand) -> Option<IntentReceipt>;
}

/// Why a command was not queued.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    Capacity,
    Closed,
}

/// A refused `try_submit`. The command is handed back so the caller can complete any receipt
/// outside every lock (Amendment R3 §R3.1).
#[derive(Debug)]
pub struct Refusal {
    pub reason: Refused,
    pub command: Box<DeliveryCommand>,
}

/// Today's engine: the 256-command inbound queue in front of the 8 sharded workers.
pub struct ShardedScheduler {
    inbound: Arc<Inbound>,
    terminal_retries: Arc<Semaphore>,
    _monitor: super::queue::Monitor,
}
enum Inbound {
    Raw(mpsc::Sender<DeliveryCommand>),
    Measured(super::queue::Sender<DeliveryCommand>),
}
impl Inbound {
    async fn send(
        &self,
        command: DeliveryCommand,
    ) -> Result<(), mpsc::error::SendError<DeliveryCommand>> {
        match self {
            Self::Raw(sender) => {
                let mut wait = super::queue::Wait::new("inbound");
                let result = sender.send(command).await;
                wait.finish(if result.is_ok() { "accepted" } else { "closed" });
                result
            }
            Self::Measured(sender) => sender.send(command).await,
        }
    }
    fn try_send(&self, command: DeliveryCommand) -> Result<(), Refusal> {
        let result = match self {
            Self::Raw(sender) => sender.try_send(command),
            Self::Measured(sender) => sender.try_send(command),
        };
        result.map_err(|error| {
            let (reason, command) = match error {
                TrySendError::Full(command) => (Refused::Capacity, command),
                TrySendError::Closed(command) => (Refused::Closed, command),
            };
            Refusal {
                reason,
                command: Box::new(command),
            }
        })
    }
    fn measured(&self) -> bool {
        matches!(self, Self::Measured(_))
    }
}
impl ShardedScheduler {
    /// Create the production channel with exact queued depth, residence and oldest age.
    pub fn channel(capacity: usize) -> (Self, super::queue::Input<DeliveryCommand>) {
        let inventory = Arc::new(super::queue::Inventory::new("inbound"));
        let monitor = inventory.monitor();
        let (sender, receiver) = super::queue::channel(capacity, inventory);
        metrics::gauge!("cmaeg_delivery_queue_capacity", "stage" => "inbound").set(capacity as f64);
        (
            Self {
                inbound: Arc::new(Inbound::Measured(sender)),
                terminal_retries: Arc::new(Semaphore::new(MAX_TERMINAL_RETRIES)),
                _monitor: monitor,
            },
            receiver.into(),
        )
    }

    pub fn new(inbound: mpsc::Sender<DeliveryCommand>) -> Self {
        let monitor = super::queue::inbound_monitor(&inbound);
        Self {
            inbound: Arc::new(Inbound::Raw(inbound)),
            terminal_retries: Arc::new(Semaphore::new(MAX_TERMINAL_RETRIES)),
            _monitor: monitor,
        }
    }
}
impl DeliverySink for ShardedScheduler {
    /// Waits for room in the inbound queue. Stream commands carry no receipt
    /// a caller must complete, so a closed queue is reported without them.
    fn submit(&self, c: DeliveryCommand) -> BoxFuture<'_, Result<(), Refused>> {
        Box::pin(async move { self.inbound.send(c).await.map_err(|_| Refused::Closed) })
    }
    /// Never drops a refused command itself, so a receipt it carries is never
    /// completed implicitly, possibly under a caller's lock.
    fn try_submit(&self, c: DeliveryCommand) -> Result<(), Refusal> {
        let mut wait = (!self.inbound.measured()).then(|| super::queue::Wait::new("inbound"));
        let result = self.inbound.try_send(c);
        if let Some(wait) = &mut wait {
            wait.finish(match &result {
                Ok(_) => "accepted",
                Err(refusal) => match refusal.reason {
                    Refused::Capacity => "full",
                    Refused::Closed => "closed",
                },
            });
        }
        result
    }
    fn terminal(&self, turn: Arc<LaunchRequest>, outcome: TurnOutcome) {
        let deadline = Instant::now() + TERMINAL_RETRY_TIMEOUT;
        let reason = failure_reason(&outcome);
        let command = DeliveryCommand::StreamOutcome {
            turn,
            outcome,
            answer_response_id: None,
            accepted_deadline: None,
            recovery: None,
        };
        let Err(refusal) = self.try_submit(command) else {
            return;
        };
        let trace = refusal.command.trace();
        if refusal.reason == Refused::Closed {
            trace.in_scope(|| terminal_dropped(reason, "closed"));
            return;
        }
        // Acquire before spawning: a stalled sink retains at most 64 retry commands.
        let Ok(permit) = self.terminal_retries.clone().try_acquire_owned() else {
            trace.in_scope(|| terminal_dropped(reason, "saturated"));
            return;
        };
        let inbound = self.inbound.clone();
        tokio::spawn(
            async move {
                let _permit = permit;
                tokio::select! {
                    // Include scheduling delay and reject sends even if capacity appears at the deadline.
                    biased;
                    _ = tokio::time::sleep_until(deadline) => terminal_dropped(reason, "full"),
                    result = inbound.send(*refusal.command) => {
                        if result.is_err() {
                            terminal_dropped(reason, "closed");
                        }
                    }
                }
            }
            .instrument(trace),
        );
    }
    fn preflight(&self, _c: &DeliveryCommand) -> Option<IntentReceipt> {
        None
    }
}

fn terminal_dropped(reason: &'static str, cause: &'static str) {
    metrics::counter!(names::DELIVERY_TERMINAL_DROPPED,
        names::REASON => reason, names::CAUSE => cause)
    .increment(1);
    tracing::warn!(reason, cause, "turn failure could not reach delivery sink");
}

/// Only reviewed failure codes become labels; arbitrary provider codes fall back to the kind.
fn failure_reason(outcome: &TurnOutcome) -> &'static str {
    if let TurnOutcome::Failed { code, .. } = outcome {
        match code.as_str() {
            "turn_timeout" => "turn_timeout",
            "stream_lost" => "stream_lost",
            "provider_busy" => "provider_busy",
            "provider_unavailable" => "provider_unavailable",
            "provider_rejected" => "provider_rejected",
            "delivery_unavailable" => "delivery_unavailable",
            "output_too_large" => "output_too_large",
            _ => "failed",
        }
    } else {
        outcome.kind()
    }
}

#[cfg(test)]
#[path = "router_tests.rs"]
mod tests;
