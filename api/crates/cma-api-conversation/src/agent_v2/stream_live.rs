use super::{
    cursor,
    error::Error,
    stream::{Following, Frame},
};
use axum::response::sse::Event;
use cma_conversation_service::conversation_live_attachment;
use layer2_core::sandbox::{
    agent_event_read_diagnostics as read_diagnostics, AgentLiveDelivery, AgentLiveEvent,
    AgentLiveFragmentKind, AgentLiveInterruption,
};
use serde_json::json;
use sha2::{Digest, Sha256};
use uuid::Uuid;

impl Following {
    pub(super) fn queue_gap(&mut self, frames: Option<u64>, reason: &str) {
        self.pending.push_back(self.gap_frame(frames, reason));
    }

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

    pub(super) fn current_live_fragment(&self, fragment: &AgentLiveDelivery) -> bool {
        fragment.agent_id == self.header.id
            && Some(fragment.runtime_generation) == self.header.runtime_generation
            && Some(fragment.turn_sequence) == self.header.active_turn
            && (fragment.kind == AgentLiveFragmentKind::Thought
                || fragment.after_seq >= self.committed_message)
    }

    pub(super) fn queue_live(&mut self, mut had_live_input: bool) {
        use tokio::sync::broadcast::error::TryRecvError;

        let owner = self
            .watching
            .as_ref()
            .and_then(conversation_live_attachment::attached_owner);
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
                    if fragment.agent_id != self.header.id {
                        continue;
                    }
                    // The unread records may start the fragment's Turn.
                    if fragment.after_seq > self.header.head {
                        self.held = Some(fragment);
                        break;
                    }
                    if self.current_live_fragment(&fragment) {
                        if fragments
                            .last_mut()
                            .is_some_and(|previous| previous.coalesce_legacy(&fragment, 16 * 1024))
                        {
                            continue;
                        }
                        fragments.push(fragment);
                    } else if self.state.event_wake
                        && Some(fragment.turn_sequence) == self.header.active_turn
                        && Some(fragment.runtime_generation) != self.header.runtime_generation
                    {
                        self.queue_fragments(&mut fragments);
                        self.queue_gap(Some(1), "lagged");
                    }
                }
                Ok(AgentLiveEvent::Interrupted(interruption)) => {
                    self.queue_fragments(&mut fragments);
                    if had_live_input {
                        self.queue_gap(Some(1), "lagged");
                    } else {
                        self.interruption = Some(interruption);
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
                            .and_then(conversation_live_attachment::attached_owner);
                        let new_owner = self
                            .drained_attachment
                            .as_ref()
                            .is_none_or(|(previous, _)| *previous != owner);
                        if new_owner && bound.as_ref() == Some(&owner) {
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

    pub(super) async fn reattach(
        &mut self,
        interruption: AgentLiveInterruption,
        trace_id: Option<Uuid>,
    ) {
        let (outcome, failure) = if tokio::time::Instant::now() >= interruption.deadline {
            ("proof_deadline", None)
        } else if self.after == self.header.head
            && self.header.runtime_generation.is_some()
            && self.header.active_turn.is_none()
            && self
                .drained_attachment
                .as_ref()
                .is_some_and(|(owner, header)| {
                    *owner == interruption.owner && *header == self.header
                })
            && self.held.is_none()
            && self.deferred_live.is_empty()
            && self.discarded_fragments == 0
        {
            let baseline = &self.header;
            let proof = async {
                let Some(lane) = &mut self.watching else {
                    return Ok(None);
                };
                let Some(successor) =
                    conversation_live_attachment::successor(lane, &interruption).await
                else {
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
                if current == *baseline
                    && conversation_live_attachment::confirm(&successor).await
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

    fn queue_fragments(&mut self, fragments: &mut Vec<AgentLiveDelivery>) {
        self.live_batch_needs_validation |= !fragments.is_empty();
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
