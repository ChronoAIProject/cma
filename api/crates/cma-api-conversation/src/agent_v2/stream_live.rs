use super::{
    cursor,
    error::Error,
    stream::{Following, Frame},
};
use crate::replay_rules::{
    capture_drained_owner, live_disposition, live_interruption, reattach_step, stream_head_matches,
    LiveDisposition, LiveHeader, LiveInterruption, LiveKind, LiveSource, ReattachFacts,
    ReattachStep, StreamHead, StreamOwner,
};
use axum::response::sse::Event;
use layer2_core::sandbox::{
    agent_event_read_diagnostics as read_diagnostics, AgentLiveDelivery, AgentLiveEvent,
    AgentLiveFragmentKind, AgentLiveInterruption,
};
use layer2_core::{agent_ownership::OwnershipToken, sandbox::AgentEventStreamHeader};
use serde_json::json;
use sha2::{Digest, Sha256};
use uuid::Uuid;

// formal: no decision — Borrow the observed owner token fields without selecting an epoch.
pub(super) fn owner_facts(token: &OwnershipToken) -> StreamOwner<'_> {
    StreamOwner {
        agent: token.agent_id.as_str(),
        instance: &token.instance_id,
        epoch: token.epoch,
        protocol: token.protocol,
    }
}

// formal: no decision — Borrow all five fields of the observed header.
pub(super) fn header_facts(header: &AgentEventStreamHeader) -> StreamHead<'_> {
    StreamHead {
        agent: header.id.as_str(),
        created: &header.created_at,
        generation: header.runtime_generation,
        turn: header.active_turn,
        head: header.head,
    }
}

// formal: no decision — Project the original fragment identity and kind from the live delivery.
pub(super) fn live_source(fragment: &AgentLiveDelivery) -> LiveSource<'_> {
    LiveSource {
        agent: fragment.agent_id.as_str(),
        generation: fragment.runtime_generation,
        turn: fragment.turn_sequence,
        after: fragment.after_seq,
        kind: match fragment.kind {
            AgentLiveFragmentKind::Message => LiveKind::Message,
            AgentLiveFragmentKind::Thought => LiveKind::Thought,
        },
    }
}

impl Following {
    // formal: no decision — Append the gap frame selected by the live reader.
    pub(super) fn queue_gap(&mut self, frames: Option<u64>, reason: &str) {
        self.pending.push_back(self.gap_frame(frames, reason));
    }

    // formal: no decision — Render the exact current Agent, identity and turn with the supplied loss count and reason.
    pub(super) fn gap_frame(&self, frames: Option<u64>, reason: &str) -> Frame {
        let body = json!({"agent_id": self.header.id, "incarnation": self.identity,
            "turn_sequence": self.header.active_turn, "frames": frames, "reason": reason});
        Frame {
            event: Event::default()
                .event("cma.agent.live_gap")
                .data(body.to_string()),
            live: true,
            fragment: None,
            terminal: None,
        }
    }

    // formal: no decision — Borrow the current stream identity and committed message position.
    pub(super) fn live_header(&self) -> LiveHeader<'_> {
        LiveHeader {
            agent: self.header.id.as_str(),
            generation: self.header.runtime_generation,
            turn: self.header.active_turn,
            head: self.header.head,
            committed: self.committed_message,
        }
    }

    // formal: core — Classify the received fragment against this reader's current stream before queueing. | replay_rules::live_disposition
    pub(super) fn current_live_fragment(&self, fragment: &AgentLiveDelivery) -> LiveDisposition {
        live_disposition(
            self.live_header(),
            live_source(fragment),
            self.state.event_wake,
        )
    }

    // formal: core — Apply the fragment, interruption and drained owner decisions to the broadcast queue in order. | replay_rules::live_interruption
    pub(super) fn queue_live(&mut self, mut had_live_input: bool) {
        use tokio::sync::broadcast::error::TryRecvError;

        let owner = self
            .watching
            .as_ref()
            .and_then(|lane| lane.attached_owner());
        let mut fragments: Vec<AgentLiveDelivery> = Vec::new();
        for _ in 0..128 {
            let received = match self.held.take() {
                Some(fragment) => Ok(AgentLiveEvent::Fragment(fragment)),
                None => match &mut self.watching {
                    Some(watching) => watching.try_recv_event(),
                    None => break,
                },
            };
            match received {
                Ok(AgentLiveEvent::Fragment(fragment)) => {
                    had_live_input = true;
                    match self.current_live_fragment(&fragment) {
                        LiveDisposition::Ignore => continue,
                        LiveDisposition::Hold => {
                            self.held = Some(fragment);
                            break;
                        }
                        LiveDisposition::Queue => {
                            if fragments.last_mut().is_some_and(|previous| {
                                previous.coalesce_legacy(&fragment, 16 * 1024)
                            }) {
                                continue;
                            }
                            fragments.push(fragment);
                        }
                        LiveDisposition::Gap => {
                            self.queue_fragments(&mut fragments);
                            self.queue_gap(Some(1), "lagged");
                        }
                    }
                }
                Ok(AgentLiveEvent::Interrupted(interruption)) => {
                    self.queue_fragments(&mut fragments);
                    match live_interruption(had_live_input) {
                        LiveInterruption::CatchUp => self.queue_gap(Some(1), "lagged"),
                        LiveInterruption::Reattach => self.interruption = Some(interruption),
                    }
                    break;
                }
                Err(TryRecvError::Lagged(frames)) => {
                    had_live_input = true;
                    self.queue_fragments(&mut fragments);
                    self.queue_gap(Some(frames), "lagged");
                }
                Err(TryRecvError::Empty) => {
                    if let Some(owner) = owner {
                        // Keep the first drained baseline for this owner. A
                        // peer retirement can still be in flight while durable
                        // catch-up reads a later, already idle head.
                        let bound = self
                            .watching
                            .as_ref()
                            .and_then(|lane| lane.attached_owner());
                        if capture_drained_owner(
                            owner_facts(&owner),
                            self.drained_attachment
                                .as_ref()
                                .map(|(previous, _)| owner_facts(previous)),
                            bound.as_ref().map(owner_facts),
                        ) {
                            self.drained_attachment = Some((owner, self.header.clone()));
                        }
                    }
                    break;
                }
                Err(TryRecvError::Closed) => break,
            }
        }
        self.queue_fragments(&mut fragments);
    }

    // formal: core — Execute the authorized subscription and deadline checks against the original drained attachment. | replay_rules::reattach_step
    pub(super) async fn reattach(
        &mut self,
        interruption: AgentLiveInterruption,
        trace_id: Option<Uuid>,
    ) {
        let decision = reattach_step(
            ReattachFacts {
                after: self.after,
                current: header_facts(&self.header),
                drained: self
                    .drained_attachment
                    .as_ref()
                    .map(|(owner, header)| (owner_facts(owner), header_facts(header))),
                interrupted: owner_facts(&interruption.owner),
                held: self.held.is_some(),
                deferred: self.deferred_live.len(),
                discarded: self.discarded_fragments,
            },
            tokio::time::Instant::now().cmp(&interruption.deadline),
        );
        let (outcome, failure) = if decision == ReattachStep::Expired {
            ("proof_deadline", None)
        } else if decision == ReattachStep::Subscribe {
            let baseline = &self.header;
            let proof = async {
                let Some(lane) = &mut self.watching else {
                    return Ok(None);
                };
                let Some(successor) = lane.successor(&interruption).await else {
                    return Ok(None);
                };
                // The successor is already subscribed before the authorized read.
                let current = crate::durable_recovery::read(
                    self.durable_recovery,
                    interruption
                        .deadline
                        .min(self.authorization.read_deadline()),
                    self.state.reads.event_stream_header(&self.authorization),
                )
                .await
                .ok_or(Error::Unavailable)??;
                if cursor::incarnation(&current) != self.identity {
                    return Err(Error::Incarnation);
                }
                if stream_head_matches(header_facts(&current), header_facts(baseline))
                    && successor.confirm().await
                    && lane.is_empty()
                {
                    Ok(Some(successor.owner().clone()))
                } else {
                    Ok(None)
                }
            };
            match tokio::time::timeout_at(
                interruption.deadline,
                read_diagnostics::observe("reattach_header", proof),
            )
            .await
            {
                Ok((Ok(Some(owner)), _)) if tokio::time::Instant::now() < interruption.deadline => {
                    self.drained_attachment = Some((owner, self.header.clone()));
                    return;
                }
                Ok((Err(Error::Incarnation | Error::Missing), _)) => {
                    self.ended = true;
                    return;
                }
                Ok((Err(_), failure)) => ("proof_read_failed", failure),
                Err(_) | Ok((Ok(Some(_)), _)) => ("proof_deadline", None),
                Ok((Ok(None), _)) if tokio::time::Instant::now() >= interruption.deadline => {
                    ("proof_deadline", None)
                }
                Ok((Ok(None), _)) => ("successor_unproved", None),
            }
        } else {
            ("ineligible", None)
        };

        if let Some(trace_id) = trace_id {
            tracing::debug!(target: read_diagnostics::TARGET, parent: None,
                stream_trace_id = %trace_id,
                agent_sha256 = %format_args!("{:x}", Sha256::digest(self.header.id.as_str())),
                after_sequence = self.after,
                outcome,
                phase = failure.map(|failure| failure.phase),
                cause = failure.map(|failure| failure.cause),
                "Agent event stream reattachment fell back to catch-up"
            );
        }

        // Keep the cursor and any queued durable prefix. The normal catch-up
        // and release checks run before this gap can reach the caller.
        self.discarded_fragments += 1;
        self.needs_catchup = true;
    }

    // formal: core — Apply the required live batch validation before rendering the observed fragments. | replay_rules::live_batch_validation
    fn queue_fragments(&mut self, fragments: &mut Vec<AgentLiveDelivery>) {
        self.live_batch_needs_validation = crate::replay_rules::live_batch_validation(
            self.live_batch_needs_validation,
            fragments.len(),
        );
        for fragment in fragments.drain(..) {
            let mut body = json!({"agent_id": fragment.agent_id, "incarnation": self.identity,
                "turn_sequence": fragment.turn_sequence, "after_sequence": fragment.after_seq,
                "message_id": fragment.message_id, "kind": match fragment.kind {
                    AgentLiveFragmentKind::Message => "text_delta",
                    AgentLiveFragmentKind::Thought => "reasoning_summary_delta",
                }, "delta": fragment.delta});
            // Negotiate this field: existing strict consumers must keep their old shape.
            // This is this server's live observation time, not a provider generation time.
            if self.live_timestamps {
                body["observed_at"] = json!(layer2_core::now_rfc3339());
            }
            self.pending.push_back(Frame {
                event: Event::default()
                    .event("cma.agent.live")
                    .data(body.to_string()),
                live: true,
                fragment: Some(fragment),
                terminal: None,
            });
        }
    }
}
