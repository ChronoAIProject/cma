//! Event-driven tailing with a fixed fallback and current release authority.
use super::stream_live::header_facts;
use super::{cursor, error::Error, stream::Following};
use crate::replay_rules::{refresh_tail_required, wait_for_live};
use crate::stream_telemetry::{self, AgentWake, Kind, Poll};
use layer2_core::{sandbox::AgentLiveEvent, terminal_observation::WaitMode};
use std::future::pending;
use tokio::{sync::broadcast::error::RecvError, time::Instant};

impl Following {
    // formal: core — Use the exact gap, loss and held delivery observations before waiting on clocks and broadcast channels. | replay_rules::wait_for_live
    pub(super) async fn wait_for_change(&mut self) -> Result<(), Error> {
        let mut observed = None;
        self.wait_mode = WaitMode::Absent;
        // Buffered live data resumes immediately after its durable predecessor.
        if wait_for_live(
            self.initial_gap,
            self.discarded_fragments,
            self.deferred_live.len(),
            self.held.as_ref().map(|held| held.after_seq),
            self.header.head,
        ) {
            loop {
                let deadline = self.authorization.revalidation_deadline();
                let allow_live = self.held.is_none();
                let shared = self.observation.is_some();
                tokio::select! {
                    biased;
                    _ = async {
                        if let Some(deadline) = deadline { tokio::time::sleep_until(deadline).await; }
                        else { pending::<()>().await; }
                    } => { stream_telemetry::agent_wake(AgentWake::Authorization); break; }
                    _ = tokio::time::sleep_until(self.fallback_due), if self.observation.is_none() => {
                        self.fallback_due = Instant::now() + self.state.fallback_poll;
                        self.wait_mode = WaitMode::Fallback;
                        stream_telemetry::agent_wake(AgentWake::Fallback);
                        break;
                    }
                    received = async {
                        match &mut self.observation { Some(observation) => observation.changed().await, None => pending().await }
                    } => { observed = Some(received?); self.wait_mode = WaitMode::Shared; break; }
                    received = async {
                        if shared { return pending().await; }
                        match &mut self.heads { Some(heads) => heads.recv().await, None => pending().await }
                    } => {
                        if received.is_err() { self.heads = None; continue; }
                        self.wait_mode = WaitMode::Head;
                        stream_telemetry::agent_wake(AgentWake::Head);
                        break;
                    }
                    received = async {
                        if !allow_live { return pending().await; }
                        match &mut self.watching { Some(live) => live.recv_event().await, None => pending().await }
                    } => {
                        match received {
                            Ok(AgentLiveEvent::Fragment(fragment)) => self.held = Some(fragment),
                            Ok(AgentLiveEvent::Interrupted(interruption)) => {
                                self.interruption = Some(interruption);
                                stream_telemetry::agent_wake(AgentWake::Live);
                                return Ok(());
                            }
                            Err(RecvError::Lagged(count)) => self.discarded_fragments += count,
                            Err(RecvError::Closed) => { self.watching = None; continue; }
                        }
                        stream_telemetry::agent_wake(AgentWake::Live);
                        break;
                    }
                }
            }
        }
        let poll = Poll::new(Kind::AgentEventsV2);
        let result = self.refresh_tail(observed).await;
        if result.is_ok() {
            poll.complete(!self.pending.is_empty());
        }
        result
    }

    // formal: core — Compare the authorized header and the exact delivered cursor before selecting a fresh window. | replay_rules::refresh_tail_required
    async fn refresh_tail(
        &mut self,
        observed: Option<layer2_core::sandbox::AgentEventStreamHeader>,
    ) -> Result<(), Error> {
        let current = match observed {
            Some(value) => value,
            None => crate::durable_recovery::read(
                self.durable_recovery,
                self.authorization.read_deadline(),
                self.state
                    .reads
                    .current_event_stream_header(&self.authorization),
            )
            .await
            .ok_or(Error::Unavailable)??,
        };
        if cursor::incarnation(&current) != self.identity {
            return Err(Error::Incarnation);
        }
        if refresh_tail_required(
            header_facts(&self.header),
            header_facts(&current),
            self.after,
        ) {
            self.header = current;
            // A hint is never replay authority. Keep the existing page and tail
            // proofs, plus per-durable-frame release checks, after head changes.
            return Box::pin(self.fill()).await;
        }
        self.queue_tail();
        // This snapshot is the live batch's release fence. No IO occurs between
        // it, queuing, and the first frame leaving this poll of the response.
        if self
            .pending
            .front()
            .is_some_and(|frame| frame.fragment.is_some())
        {
            self.live_batch_needs_validation = false;
        }
        Ok(())
    }
}
