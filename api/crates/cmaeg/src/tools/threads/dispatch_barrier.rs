//! Process-local admission and a bounded, hash-chained effect journal.
use cma_resource_execution_protocol::{Digest, EffectJournalV1, Generation};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use tokio::sync::Notify;

use super::sender_stop::{digest, StopError};

const MAX_CHANNELS: usize = 4096;
const MAX_IN_FLIGHT: usize = 256;

#[derive(Default)]
pub(super) struct DispatchBarrierTable(Mutex<BTreeMap<Digest, Arc<DispatchBarrier>>>);

impl DispatchBarrierTable {
    pub fn existing(&self, scope: &Digest) -> Option<Arc<DispatchBarrier>> {
        self.0.lock().unwrap().get(scope).cloned()
    }

    pub fn channel(&self, scope: Digest) -> Result<Arc<DispatchBarrier>, StopError> {
        let mut channels = self.0.lock().unwrap();
        if let Some(channel) = channels.get(&scope) {
            return Ok(channel.clone());
        }
        // Closed entries are tombstones: eviction would readmit stale snapshots.
        if channels.len() == MAX_CHANNELS {
            return Err(StopError::Capacity);
        }
        let channel = Arc::new(DispatchBarrier::default());
        channels.insert(scope, channel.clone());
        Ok(channel)
    }
}

pub(super) struct DispatchBarrier {
    state: Mutex<State>,
    drained: Notify,
    pub closing: tokio::sync::Mutex<Option<super::sender_stop::Closing>>,
}

struct State {
    closing: bool,
    minimum_version: u64,
    sequence: Generation,
    active: BTreeMap<Generation, Digest>,
    journal: EffectJournalV1,
}

impl Default for DispatchBarrier {
    fn default() -> Self {
        Self {
            state: Mutex::new(State {
                closing: false,
                minimum_version: 0,
                sequence: Generation::new(1).unwrap(),
                active: BTreeMap::new(),
                journal: EffectJournalV1 {
                    high_water: 0,
                    digest: digest(&"cmaeg.discord-thread-effects.v1"),
                    unresolved_count: 0,
                },
            }),
            drained: Notify::new(),
            closing: tokio::sync::Mutex::new(None),
        }
    }
}

impl DispatchBarrier {
    pub fn begin(
        self: &Arc<Self>,
        version: u64,
        operation: Digest,
    ) -> Result<DispatchPermit, StopError> {
        let mut state = self.state.lock().unwrap();
        if state.closing || version < state.minimum_version {
            return Err(StopError::Revoked);
        }
        if state.active.len() == MAX_IN_FLIGHT
            || u64::from(state.journal.unresolved_count) + state.active.len() as u64
                >= u64::from(u32::MAX)
        {
            return Err(StopError::Capacity);
        }
        let sequence = state
            .sequence
            .successor()
            .map_err(|_| StopError::Capacity)?;
        state.sequence = sequence;
        state.journal.high_water = sequence.get();
        state.journal.digest = digest(&(&state.journal.digest, sequence, &operation, "begin"));
        state.active.insert(sequence, operation);
        Ok(DispatchPermit {
            barrier: self.clone(),
            sequence,
            started: false,
            outcome: "not_sent",
        })
    }

    pub fn close(&self) {
        self.state.lock().unwrap().closing = true;
    }

    pub async fn drain(&self) -> Result<(Generation, EffectJournalV1), StopError> {
        loop {
            let notified = self.drained.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            {
                let state = self.state.lock().unwrap();
                if state.active.is_empty() {
                    if state.journal.unresolved_count != 0 {
                        return Err(StopError::Uncertain);
                    }
                    return Ok((
                        state
                            .sequence
                            .successor()
                            .map_err(|_| StopError::Capacity)?,
                        state.journal.clone(),
                    ));
                }
            }
            notified.await;
        }
    }

    pub fn reopen(&self, version: u64) -> bool {
        let mut state = self.state.lock().unwrap();
        if !state.closing
            || !state.active.is_empty()
            || state.journal.unresolved_count != 0
            || version <= state.minimum_version
        {
            return false;
        }
        state.minimum_version = version;
        // Reserve the barrier and stop sequences before a later registration.
        state.sequence = state
            .sequence
            .successor()
            .and_then(|v| v.successor())
            .expect("validated stop sequence");
        state.closing = false;
        true
    }

    #[cfg(test)]
    pub fn is_closing(&self) -> bool {
        self.state.lock().unwrap().closing
    }
}

/// Admission starts before credential reads. Dropping a started HTTP call is
/// unresolved evidence, even when cancellation releases the local task.
pub(crate) struct DispatchPermit {
    barrier: Arc<DispatchBarrier>,
    sequence: Generation,
    started: bool,
    outcome: &'static str,
}

impl DispatchPermit {
    pub fn start(&mut self) -> Result<(), StopError> {
        let state = self.barrier.state.lock().unwrap();
        if state.closing {
            return Err(StopError::Revoked);
        }
        self.started = true;
        self.outcome = "unresolved";
        Ok(())
    }

    pub fn finish_dispatch(mut self, result: &Result<impl Sized, crate::discord::RestError>) {
        self.outcome = match result {
            Ok(_) => "confirmed",
            Err(crate::discord::RestError::Unknown | crate::discord::RestError::Unavailable) => {
                "unresolved"
            }
            Err(_) => "refused",
        };
    }
}

impl Drop for DispatchPermit {
    fn drop(&mut self) {
        let mut state = self.barrier.state.lock().unwrap();
        let operation = state
            .active
            .remove(&self.sequence)
            .expect("one permit per registration");
        state.journal.digest = digest(&(
            &state.journal.digest,
            self.sequence,
            operation,
            self.outcome,
        ));
        if self.started && self.outcome == "unresolved" {
            state.journal.unresolved_count += 1;
        }
        if state.closing && state.active.is_empty() {
            self.barrier.drained.notify_waiters();
        }
    }
}
