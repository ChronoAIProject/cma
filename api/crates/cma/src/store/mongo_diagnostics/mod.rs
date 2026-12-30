//! Metadata-only Mongo diagnostics. Never format a command, reply, error or address.
use super::mongo_latency::connection_key;
use cma_kit_mongo::diagnostics::{
    diagnostic_detail, diagnostic_retention, diagnostic_sample_ordinal,
};
use layer2_core::diagnostic_context::DiagnosticContext;
use mongodb::event::cmap::CmapEvent;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
mod metadata_hook;
pub(super) mod output;
mod periodic {
    use super::{micros, output, summary, Diagnostics};
    use tokio::task::JoinHandle;

    pub(super) fn start(diagnostics: &Diagnostics) -> Option<JoinHandle<()>> {
        let pool = diagnostics.1;
        cma_kit_mongo::diagnostics::start_periodic_diagnostics(&diagnostics.0, move |shared| {
            let (completed, commands, holds, oldest_hold_us, untracked) = {
                let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
                let oldest = state
                    .holds
                    .values()
                    .map(|hold| micros(hold.start.elapsed()))
                    .max()
                    .unwrap_or(0);
                let untracked = state.summary.untracked;
                (
                    state.summary.drain(),
                    state.commands.len(),
                    state.holds.len(),
                    oldest,
                    untracked,
                )
            };
            drop(shared);
            // Never hold an observer mutex while formatting or writing logs.
            summary::emit(Some(completed));
            output::send(output::Record::Pool {
                pool,
                commands,
                holds,
                oldest_hold_us,
                untracked,
            });
        })
    }

    #[cfg(test)]
    include!("periodic_tests.rs");
}
mod readiness;
#[cfg(test)]
pub(crate) use readiness::attach as attach_readiness_fixture;
mod summary;
use sha2::{Digest, Sha256};
use summary::Summary;
const MAX_PENDING: usize = 4096;
const SLOW: Duration = Duration::from_millis(100);
const SAMPLE_EVERY: u64 = 100;

#[derive(Clone)]
pub(super) struct Command {
    context: DiagnosticContext,
    pool: &'static str,
    hold_hash: Arc<str>,
    command: &'static str,
    collection: &'static str,
    session: bool,
    transaction: bool,
    transaction_known: bool,
    outcome_known: bool,
    failure: DriverFailure,
    sampled: bool,
    check: Option<Arc<crate::readiness_diagnostics::Progress>>,
    operation: u64,
}
#[derive(Clone, Copy, Default)]
struct DriverFailure {
    kind: Option<&'static str>,
    code: Option<i32>,
}
struct Hold {
    hash: Arc<str>,
    start: Instant,
    context: DiagnosticContext,
    last: Option<Command>,
    commands: u64,
    sampled: bool,
    check: Option<Arc<crate::readiness_diagnostics::Progress>>,
}
struct State {
    salt: [u8; 16],
    commands: HashMap<(u64, u64), Command>,
    holds: HashMap<u64, Hold>,
    command_sequence: u64,
    checkout_sequence: u64,
    summary: Summary,
}
#[derive(Clone)]
pub(super) struct Diagnostics(
    Arc<Mutex<State>>,
    &'static str,
    Option<Arc<crate::readiness_diagnostics::Recorder>>,
);
impl Default for Diagnostics {
    fn default() -> Self {
        output::initialize();
        Self(
            Arc::new(Mutex::new(State {
                salt: *uuid::Uuid::new_v4().as_bytes(),
                commands: HashMap::new(),
                holds: HashMap::new(),
                command_sequence: 0,
                checkout_sequence: 0,
                summary: Summary::default(),
            })),
            "general",
            None,
        )
    }
}
pub(super) fn install(
    options: &mut mongodb::options::ClientOptions,
    pool: &'static str,
) -> Option<Diagnostics> {
    let value = std::env::var(crate::config::MONGO_DIAGNOSTICS_ENABLED);
    install_configured(options, pool, value.as_deref().ok())
}
pub(super) fn install_configured(
    options: &mut mongodb::options::ClientOptions,
    pool: &'static str,
    value: Option<&str>,
) -> Option<Diagnostics> {
    if value != Some("true") || !output::initialize() {
        // Count commands in an output recording scope even when detailed
        // diagnostics are disabled; the hook never requests query text.
        metadata_hook::install(options, None);
        return None;
    }
    let diagnostics = Diagnostics(
        Diagnostics::default().0,
        pool,
        crate::readiness_diagnostics::configured(),
    );
    metadata_hook::install(options, Some(diagnostics.clone()));
    // Dropping the handle detaches; the task only keeps a Weak client state.
    drop(periodic::start(&diagnostics));
    Some(diagnostics)
}
impl Diagnostics {
    fn started(&self, key: u64, mut command: Command) -> Option<u64> {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let (id, sampled) = diagnostic_sample_ordinal(state.command_sequence, SAMPLE_EVERY);
        state.command_sequence = id;
        command.sampled = sampled;
        command.pool = self.1;
        command.operation = self.2.as_ref().map_or(0, |r| r.next_id());
        if let Some(hold) = state.holds.get_mut(&key) {
            command.hold_hash = hold.hash.clone();
            if command.check.is_none() {
                command.check = hold.check.clone();
            }
            hold.commands = hold.commands.saturating_add(1);
            hold.last = Some(command.clone());
        }
        let (retain_entry, untracked) =
            diagnostic_retention(state.commands.len(), MAX_PENDING, state.summary.untracked);
        if !retain_entry {
            state.summary.untracked = untracked;
            return None;
        }
        state.commands.insert((key, id), command.clone());
        drop(state);
        readiness::event(self.2.as_ref(), &command, "command_started", Duration::ZERO);
        if command.sampled {
            command.emit("started", Duration::ZERO, None, 0, false);
        }
        Some(id)
    }
    fn finished(
        &self,
        key: u64,
        id: u64,
        duration: Duration,
        docs: Option<u64>,
        failure: Option<DriverFailure>,
        outcome_known: bool,
    ) {
        let failed = failure.is_some();
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let Some(mut command) = state.commands.remove(&(key, id)) else {
            return;
        };
        command.pool = self.1;
        command.outcome_known = outcome_known;
        let hold_us = state
            .holds
            .get(&key)
            .map_or(0, |h| micros(h.start.elapsed()));
        let completed = state
            .summary
            .record(&command, "command", duration, docs, failed);
        drop(state);
        readiness::event(
            self.2.as_ref(),
            &command,
            if failed {
                "command_failed"
            } else if outcome_known {
                "command_succeeded"
            } else {
                "command_completed"
            },
            duration,
        );
        summary::emit(completed);
        let (emit_detail, deferred_start) = diagnostic_detail(
            command.sampled,
            duration.as_nanos(),
            SLOW.as_nanos(),
            failed,
        );
        if emit_detail {
            // Unsampled starts are deferred until completion so every slow command
            // retains its started metadata without logging every fast command.
            if deferred_start {
                command.emit("started", Duration::ZERO, None, 0, true);
            }
            command.failure = failure.unwrap_or_default();
            command.emit(
                if failed {
                    "failed"
                } else if outcome_known {
                    "succeeded"
                } else {
                    "completed"
                },
                duration,
                docs,
                hold_us,
                false,
            );
        }
    }
    pub(super) fn cmap(&self, event: &CmapEvent) {
        match event {
            CmapEvent::ConnectionCheckoutStarted(_) => {
                let mut metadata = context_command(DiagnosticContext::current());
                metadata.pool = self.1;
                readiness::event(
                    self.2.as_ref(),
                    &metadata,
                    "checkout_started",
                    Duration::ZERO,
                );
            }
            CmapEvent::ConnectionCheckedOut(event) => {
                let context = DiagnosticContext::current();
                let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
                let (sequence, sampled) =
                    diagnostic_sample_ordinal(state.checkout_sequence, SAMPLE_EVERY);
                state.checkout_sequence = sequence;
                let mut hash = Sha256::new();
                hash.update(state.salt);
                hash.update(state.checkout_sequence.to_le_bytes());
                let hold_hash: Arc<str> = format!("{:x}", hash.finalize()).into();
                let (retain_entry, untracked) =
                    diagnostic_retention(state.holds.len(), MAX_PENDING, state.summary.untracked);
                if retain_entry {
                    state.holds.insert(
                        connection_key(&event.address, event.connection_id),
                        Hold {
                            hash: hold_hash.clone(),
                            start: Instant::now(),
                            context: context.clone(),
                            last: None,
                            commands: 0,
                            sampled,
                            check: crate::readiness_diagnostics::Progress::current(),
                        },
                    );
                } else {
                    state.summary.untracked = untracked;
                }
                let mut metadata = context_command(context);
                metadata.pool = self.1;
                metadata.hold_hash = hold_hash;
                let completed =
                    state
                        .summary
                        .record(&metadata, "checkout", event.duration, None, false);
                drop(state);
                readiness::event(self.2.as_ref(), &metadata, "checked_out", event.duration);
                summary::emit(completed);
                let (emit_detail, _) =
                    diagnostic_detail(sampled, event.duration.as_nanos(), SLOW.as_nanos(), false);
                if emit_detail {
                    metadata.emit("checked_out", event.duration, None, 0, false);
                }
            }
            CmapEvent::ConnectionCheckedIn(event) => {
                self.returned(connection_key(&event.address, event.connection_id), false)
            }
            CmapEvent::ConnectionClosed(event) => {
                self.returned(connection_key(&event.address, event.connection_id), true)
            }
            CmapEvent::ConnectionCheckoutFailed(event) => {
                let mut command = context_command(DiagnosticContext::current());
                command.pool = self.1;
                let completed = self
                    .0
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .summary
                    .record(&command, "checkout", event.duration, None, true);
                summary::emit(completed);
                readiness::event(self.2.as_ref(), &command, "checkout_failed", event.duration);
                command.emit("checkout_failed", event.duration, None, 0, false);
            }
            _ => readiness::lifecycle(self.2.as_ref(), self.1, event),
        }
    }
    fn returned(&self, key: u64, closed: bool) {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let Some(hold) = state.holds.remove(&key) else {
            return;
        };
        state
            .commands
            .retain(|(connection, _), _| *connection != key);
        let duration = hold.start.elapsed();
        let mut command = hold
            .last
            .unwrap_or_else(|| context_command(hold.context.clone()));
        command.pool = self.1;
        command.hold_hash = hold.hash;
        command.check = hold.check;
        // A pinned transaction may run several commands/phases. Do not assign
        // its whole physical hold to the last command or count it repeatedly.
        if hold.commands > 1 {
            command.command = "multiple";
            command.collection = "multiple";
            command.context = hold.context;
        }
        let completed = state
            .summary
            .record(&command, "hold", duration, None, closed);
        drop(state);
        readiness::event(
            self.2.as_ref(),
            &command,
            if closed {
                "connection_closed"
            } else {
                "checked_in"
            },
            duration,
        );
        summary::emit(completed);
        let (emit_detail, _) =
            diagnostic_detail(hold.sampled, duration.as_nanos(), SLOW.as_nanos(), closed);
        if emit_detail {
            command.emit(
                if closed {
                    "connection_closed"
                } else {
                    "checked_in"
                },
                duration,
                None,
                micros(duration),
                false,
            );
        }
    }
}
fn context_command(context: DiagnosticContext) -> Command {
    Command {
        context,
        pool: "general",
        hold_hash: "none".into(),
        command: "none",
        collection: "none",
        session: false,
        transaction: false,
        transaction_known: false,
        outcome_known: false,
        failure: DriverFailure::default(),
        sampled: false,
        check: crate::readiness_diagnostics::Progress::current(),
        operation: 0,
    }
}
fn metadata(name: &str, collection: &str, session: bool, sampled: bool) -> Command {
    let command = cma_kit_mongo::diagnostics::command_label(name);
    let collection = super::isolation::COLLECTIONS
        .iter()
        .copied()
        .find(|known| *known == collection)
        .unwrap_or("other");
    Command {
        context: DiagnosticContext::current(),
        pool: "general",
        hold_hash: "none".into(),
        command,
        collection,
        session,
        transaction: false,
        transaction_known: false,
        outcome_known: false,
        failure: DriverFailure::default(),
        sampled,
        check: crate::readiness_diagnostics::Progress::current(),
        operation: 0,
    }
}
fn micros(duration: Duration) -> u64 {
    duration.as_micros().min(u128::from(u64::MAX)) as u64
}
impl Command {
    fn emit(
        &self,
        event: &'static str,
        duration: Duration,
        docs: Option<u64>,
        hold_us: u64,
        deferred: bool,
    ) {
        output::send(output::Record::Detail {
            command: self.clone(),
            event,
            duration,
            docs,
            hold_us,
            deferred,
        });
    }
    fn write(
        &self,
        event: &'static str,
        duration: Duration,
        docs: Option<u64>,
        hold_us: u64,
        deferred: bool,
        queue_delay_us: u64,
    ) {
        tracing::info!(target: "mongo_diagnostic", parent: None,
            event, outcome_known = self.outcome_known, queue_delay_us, pool = self.pool, hold_hash = %self.hold_hash, route = self.context.route.as_ref(), request_hash = %self.context.request_hash,
            worker = self.context.worker, phase = self.context.phase,
            command = self.command, collection = self.collection,
            driver_kind = self.failure.kind, driver_code = self.failure.code,
            duration_us = micros(duration), docs_returned = docs.unwrap_or(0), docs_returned_known = docs.is_some(), session = self.session,
            transaction = self.transaction, transaction_known = self.transaction_known, command_duration_scope = "driver_command_span", connection_hold_elapsed_us = hold_us,
            sample_every = SAMPLE_EVERY, slow = duration >= SLOW, deferred,
            "MongoDB diagnostic event");
    }
}
#[cfg(test)]
mod tests;

#[cfg(test)]
mod mongo_tests;
