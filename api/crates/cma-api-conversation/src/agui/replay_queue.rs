//! Shared observation projects one source event at a time. Text retains its
//! separately bounded original payload while emitting only one chunk per poll.
use super::*;
use crate::replay_rules::{
    discovery_step, replay_queue_step, text_step, DiscoveryStep, ReplayQueueStep, TextStep,
};

/// Preserve discovery computed before shared-viewer failure redaction, without
/// changing the failure or attaching its availability to another log entry.
// formal: core — Apply the matched sequence suffix to the existing AG-UI JSON events. | replay_rules::discovery_step
pub(super) fn retain_output_discovery(
    pending: &mut VecDeque<AguiEvent>,
    sequence: u64,
    availability: Option<layer2_core::sandbox::AgentRetainedOutputAvailability>,
) {
    if let Some(availability) = availability {
        for event in pending.iter_mut().rev() {
            match discovery_step(sequence, event.seq, event.kind) {
                DiscoveryStep::Stop => break,
                DiscoveryStep::Skip => continue,
                DiscoveryStep::Attach => {
                    event.body["cma:retainedOutput"] = serde_json::json!(availability);
                }
            }
        }
    }
}

#[derive(Default)]
pub(super) struct ReplayQueue {
    pub sources: VecDeque<layer2_core::sandbox::AgentVisibleLogEntry>,
    text: Option<Text>,
}
struct Text {
    content: String,
    offset: usize,
    stage: u8,
    event: AguiEvent,
    role: &'static str,
    sequence: u64,
}
impl ReplayQueue {
    // formal: no decision — Observe whether either source remains queued.
    pub fn empty(&self) -> bool {
        self.sources.is_empty() && self.text.is_none()
    }
    // formal: core — Preserve the original content and role while starting the selected message. | replay_rules::agui_text_role
    pub fn begin_text(&mut self, entry: &mut AgentLogEntry, turn: u64) -> bool {
        use crate::replay_rules::{agui_text_role, AguiTextRole};
        let (kind, content) = match &mut entry.kind {
            AgentLogKind::OwnerMessage { content } => (AguiTextRole::User, Some(content)),
            AgentLogKind::AgentMessage { content } => (AguiTextRole::Assistant, Some(content)),
            _ => (AguiTextRole::Other, None),
        };
        let Some(role) = agui_text_role(kind) else {
            return false;
        };
        let content = std::mem::take(content.expect("message content"));
        self.text = Some(Text {
            content,
            offset: 0,
            stage: 0,
            role,
            sequence: entry.seq,
            event: AguiEvent {
                kind: "TEXT_MESSAGE_START",
                thread_id: entry.agent_id.to_string(),
                run_id: turn.to_string(),
                body: serde_json::Value::Null,
                timestamp: Some(entry.appended_at.clone()),
                seq: None,
                live: false,
            },
        });
        true
    }
    // formal: core — Emit the selected UTF-8 byte range, with a sequence only on the final frame. | replay_rules::text_step
    pub fn next_text(&mut self) -> Option<AguiEvent> {
        let text = self.text.as_mut()?;
        let mut event = text.event.clone();
        let id = format!("msg_{}", text.sequence);
        match text_step(text.stage, text.content.as_bytes(), text.offset) {
            TextStep::Start => {
                event.body = serde_json::json!({"messageId": id, "role": text.role});
                text.stage = 1;
            }
            TextStep::Delta { end, complete } => {
                event.kind = "TEXT_MESSAGE_CONTENT";
                event.body =
                    serde_json::json!({"messageId": id, "delta": &text.content[text.offset..end]});
                text.offset = end;
                if complete {
                    text.stage = 2;
                }
            }
            TextStep::Finish => {
                event.kind = "TEXT_MESSAGE_END";
                event.seq = Some(text.sequence);
                event.body = serde_json::json!({"messageId": id});
                self.text = None;
            }
        }
        Some(event)
    }
}

impl Following {
    // formal: core — Apply the queue priority before the next authorized source row is projected. | replay_rules::replay_queue_step
    pub(super) fn prepare_shared_frame(
        &mut self,
    ) -> Result<(), layer2_core::sandbox::AgentReadError> {
        match replay_queue_step(
            self.observation.is_some(),
            self.pending.len(),
            self.replay_queue.text.is_some(),
            self.replay_queue.sources.len(),
        ) {
            ReplayQueueStep::Wait => return Ok(()),
            ReplayQueueStep::ContinueText => {
                self.pending
                    .push_back(self.replay_queue.next_text().expect("queued text"));
                return Ok(());
            }
            ReplayQueueStep::Read | ReplayQueueStep::Empty => {}
        }
        if let Some(entry) = self.replay_queue.sources.pop_front() {
            let retained_output = entry.retained_output;
            if let Some(kind) = entry.kind {
                let mut entry = AgentLogEntry {
                    agent_id: self.id.clone(),
                    seq: entry.seq,
                    appended_at: entry.appended_at,
                    kind,
                };
                let started = match entry.kind {
                    AgentLogKind::TurnStarted { turn_sequence, .. } => Some(turn_sequence),
                    _ => None,
                };
                let Some(turn) = crate::replay_rules::agui_turn(self.run, self.turn, started)
                else {
                    self.ended = true;
                    self.replay_queue.sources.clear();
                    return Ok(());
                };
                self.turn = turn;
                self.after = entry.seq;
                self.approvals.observe(&entry);
                if matches!(entry.kind, AgentLogKind::AgentMessage { .. }) {
                    self.committed_message_seq = entry.seq;
                }
                if self.replay_queue.begin_text(&mut entry, self.turn) {
                    self.pending
                        .push_back(self.replay_queue.next_text().unwrap());
                } else {
                    let events = project(&entry, self.turn);
                    let bytes = events
                        .iter()
                        .try_fold(0_usize, |total, event| {
                            serde_json::to_vec(event).map(|value| total + value.len())
                        })
                        .map_err(|error| {
                            layer2_core::sandbox::AgentReadError::Corrupt(error.to_string())
                        })?;
                    if !crate::replay_rules::agui_budget(events.len(), bytes) {
                        return Err(layer2_core::sandbox::AgentReadError::Unavailable(
                            "replay payload exceeds the frame budget".into(),
                        ));
                    }
                    self.pending.extend(events);
                }
                retain_output_discovery(&mut self.pending, entry.seq, retained_output);
                if crate::replay_rules::agui_close(self.run, ending(&entry.kind)) {
                    self.ended = true;
                    self.replay_queue.sources.clear();
                }
            } else {
                self.after = entry.seq;
                self.pending.push_back(AguiEvent {
                    kind: "STATE_DELTA",
                    thread_id: self.id.to_string(),
                    run_id: self.turn.to_string(),
                    body: serde_json::json!({"delta": []}),
                    timestamp: Some(entry.appended_at),
                    seq: Some(entry.seq),
                    live: false,
                });
            }
        } else if self.header.as_ref().is_some_and(|header| {
            crate::replay_rules::live_tail_ready(true, self.after, header.head)
        }) {
            let pending = self.approvals.clone().into_entries();
            self.interrupt_current(
                self.header.as_ref().and_then(|header| header.active_turn),
                &pending,
            );
        }
        if crate::replay_rules::agui_drain(
            self.replay_queue.sources.len(),
            self.replay_queue.text.is_some(),
            self.through,
            self.after,
        ) {
            self.ended = true;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::replay_rules::{
        discovery_step, replay_queue_step, text_step, DiscoveryStep, ReplayQueueStep, TextStep,
    };
    #[test]
    fn lazy_text_is_identical_to_bounded_projection_including_empty_unicode_and_reconnect_cursor() {
        for content in [
            String::new(),
            "😀\n".repeat(20000),
            "large".repeat(1024 * 1024),
        ] {
            let mut entry = AgentLogEntry {
                agent_id: AgentId("agent".into()),
                seq: 17,
                appended_at: "2026-11-16T00:00:00Z".into(),
                kind: AgentLogKind::AgentMessage { content },
            };
            let expected = project(&entry, 3);
            let mut queue = ReplayQueue::default();
            assert!(queue.begin_text(&mut entry, 3));
            for (index, expected_frame) in expected.iter().enumerate() {
                let frame = queue.next_text().unwrap();
                assert_eq!(&frame, expected_frame);
                assert!(serde_json::to_vec(&frame).unwrap().len() < 64 * 1024);
                assert_eq!(frame.seq, (index + 1 == expected.len()).then_some(17));
            }
            assert!(queue.empty());
        }
    }
}
