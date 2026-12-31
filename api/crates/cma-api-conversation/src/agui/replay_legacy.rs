//! Retained default replay behavior; activation is independently gated.
#[path = "replay_legacy_authorized.rs"]
pub(super) mod authorized;

use crate::replay_rules::{
    agui_close, agui_interrupt, agui_live, agui_release, agui_row, agui_source, agui_submit,
    agui_waiting, current_run, AguiRelease, AguiRow,
};
use crate::stream_telemetry::{self, CloseReason, Contract, ContractKind, Kind, Poll};
use std::{collections::VecDeque, convert::Infallible, time::Duration};

use axum::{
    http::StatusCode,
    response::{sse::KeepAlive, IntoResponse, Response, Sse},
};
use futures_util::stream;
use layer2_core::{
    sandbox::{
        Agent, AgentEventStreamAuthorization, AgentLiveDelivery, AgentLiveFragmentKind,
        AgentLiveSubscription, AgentLogEntry, AgentLogKind, AgentStatus, PendingAgentApprovals,
    },
    AgentId, Caller,
};

use super::super::events::{ending, project, AguiEvent};
use crate::{conversation::read_failure, AgentConversationState, AuthenticatedResourceCaller};

// formal: core — Reconstruct only the retained prefix before starting the submitted run. | replay_rules::agui_submit
pub(super) async fn open(
    state: AgentConversationState,
    caller: Caller,
    id: AgentId,
    after: u64,
    follow: bool,
    run: Option<u64>,
    watching: Option<AgentLiveSubscription>,
) -> Response {
    let (agent, history) = match state.reads.log_snapshot(&caller, &id).await {
        Ok(snapshot) => snapshot,
        Err(error) => return read_failure(error, "thread_not_found"),
    };
    if crate::replay_rules::agui_refusal(
        crate::replay_rules::AguiFailure::InvalidPage,
        false,
        after,
        Some(agent.conversation.last_seq),
    ) == crate::replay_rules::AguiRefusal::BeyondHead(agent.conversation.last_seq)
    {
        let mut response = crate::rest::problem_document(
            StatusCode::BAD_REQUEST,
            "cursor-beyond-end",
            "The replay cursor exceeds this Agent's durable log head.",
            "cursor_beyond_end",
        );
        response["head"] = agent.conversation.last_seq.into();
        return crate::rest::problem_response(StatusCode::BAD_REQUEST, response);
    }
    let mut open = Following {
        state,
        caller,
        id,
        after,
        turn: 0,
        pending: VecDeque::new(),
        follow,
        run,
        ended: false,
        watching,
        committed_message_seq: 0,
        held: None,
        authorization: None,
    };
    for entry in &history {
        if agui_source(after, entry.seq) {
            break;
        }
        if let AgentLogKind::TurnStarted { turn_sequence, .. } = entry.kind {
            open.turn = turn_sequence;
        }
    }
    if let Some(turn) = run {
        open.turn = turn;
        if agui_submit(run, after) {
            open.pending.push_back(AguiEvent {
                kind: "RUN_STARTED",
                thread_id: open.id.to_string(),
                run_id: turn.to_string(),
                body: serde_json::json!({}),
                timestamp: None,
                seq: None,
                live: false,
            });
        }
    }
    open.committed_message_seq = history
        .iter()
        .rev()
        .find(|entry| matches!(entry.kind, AgentLogKind::AgentMessage { .. }))
        .map_or(0, |entry| entry.seq);
    open.queue(&history);
    open.interrupt_pending(&agent, &history);
    open.queue_live(&agent);
    response(open)
}

// formal: core — Apply the original audience and selected live stream lifetime. | replay_rules::agui_release
fn response(open: Following) -> Response {
    let contract = Contract::new(ContractKind::Agui);
    let evidence = contract.clone();
    let stream = stream::unfold(open, move |mut open| {
        let evidence = evidence.clone();
        async move {
            loop {
                if let Some(event) = open.pending.pop_front() {
                    if let Some(authorization) = &open.authorization {
                        if let Err(error) =
                            open.state.reads.validate_event_stream(authorization).await
                        {
                            evidence.record(CloseReason::read(&error));
                            return None;
                        }
                    }
                    let personal = open
                        .authorization
                        .as_ref()
                        .is_none_or(AgentEventStreamAuthorization::is_personal_owner);
                    if agui_release(event.live, None, None, event.kind, personal)
                        == AguiRelease::Suppress
                    {
                        continue;
                    }
                    if matches!(event.kind, "RUN_FINISHED" | "RUN_ERROR") {
                        evidence.terminal_frame();
                    }
                    return Some((Ok::<_, Infallible>(event.sse()), open));
                }
                if !agui_live(open.ended, open.follow) {
                    evidence.replay_complete(!open.follow);
                    return None;
                }
                let wake = tokio::time::Instant::now() + Duration::from_millis(100);
                let wake = open
                    .authorization
                    .as_ref()
                    .and_then(AgentEventStreamAuthorization::revalidation_deadline)
                    .map_or(wake, |deadline| deadline.min(wake));
                tokio::time::sleep_until(wake).await;
                let poll = Poll::new(Kind::Agui);
                if let Some(authorization) = &open.authorization {
                    match open.state.reads.event_stream_snapshot(authorization).await {
                        Ok(snapshot) => open.queue_authorized(snapshot),
                        Err(error) => {
                            evidence.record(CloseReason::read(&error));
                            return None;
                        }
                    }
                    poll.complete(!open.pending.is_empty());
                    continue;
                }
                match open.state.reads.log_snapshot(&open.caller, &open.id).await {
                    Ok((agent, history)) => {
                        open.queue(&history);
                        open.interrupt_pending(&agent, &history);
                        open.queue_live(&agent);
                    }
                    Err(error) => {
                        evidence.record(CloseReason::read(&error));
                        return None;
                    }
                }
                poll.complete(!open.pending.is_empty());
            }
        }
    });
    let mut response = Sse::new(stream_telemetry::observe(stream, Kind::Agui))
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
        .into_response();
    response.extensions_mut().insert(contract);
    response
        .headers_mut()
        .insert("cache-control", "no-cache, no-store".parse().unwrap());
    response
        .headers_mut()
        .insert("x-accel-buffering", "no".parse().unwrap());
    response
}

struct Following {
    state: AgentConversationState,
    caller: Caller,
    id: AgentId,
    after: u64,
    turn: u64,
    pending: VecDeque<AguiEvent>,
    follow: bool,
    run: Option<u64>,
    ended: bool,
    watching: Option<AgentLiveSubscription>,
    committed_message_seq: u64,
    held: Option<AgentLiveDelivery>,
    authorization: Option<AgentEventStreamAuthorization>,
}

impl Following {
    // formal: core — Use the original cursor and turn before projecting a legacy event. | replay_rules::agui_row
    fn queue(&mut self, history: &[AgentLogEntry]) {
        for entry in history {
            let started = match entry.kind {
                AgentLogKind::TurnStarted { turn_sequence, .. } => Some(turn_sequence),
                _ => None,
            };
            match agui_row(self.after, entry.seq, self.run, self.turn, started) {
                AguiRow::Skip => continue,
                AguiRow::End => {
                    self.ended = true;
                    break;
                }
                AguiRow::Project(turn) => self.turn = turn,
            }
            self.after = entry.seq;
            if matches!(entry.kind, AgentLogKind::AgentMessage { .. }) {
                self.committed_message_seq = entry.seq;
            }
            self.pending.extend(project(entry, self.turn));
            if agui_close(self.run, ending(&entry.kind)) {
                self.ended = true;
                break;
            }
        }
    }

    // formal: core — Limit interruption to a pending approval on the selected turn. | replay_rules::agui_waiting
    fn interrupt_pending(&mut self, agent: &Agent, history: &[AgentLogEntry]) {
        if !agui_waiting(
            self.ended,
            self.run,
            agent.conversation.active_turn,
            agent.status == AgentStatus::WaitingApproval,
        ) {
            return;
        }
        self.interrupt_current(agent.conversation.active_turn, history);
    }

    // formal: core — Transfer only this run’s current interruption cursor. | replay_rules::current_run
    fn interrupt_current(&mut self, active_turn: Option<u64>, history: &[AgentLogEntry]) {
        if !current_run(self.ended, self.run, active_turn) {
            return;
        }
        let mut approvals = PendingAgentApprovals::default();
        for entry in history {
            approvals.observe(entry);
        }
        let mut interrupts = Vec::new();
        for entry in approvals.into_entries() {
            for mut event in project(&entry, self.turn) {
                // These are current pending state, not a replay of older cursor positions.
                event.seq = None;
                if event.kind == "RUN_FINISHED" {
                    if let Some(values) = event.body["outcome"]["interrupts"].as_array() {
                        interrupts.extend(values.iter().cloned());
                    }
                } else {
                    self.pending.push_back(event);
                }
            }
        }
        if !interrupts.is_empty() {
            // Complete this committed-state projection at the current head, never an old request.
            if let Some(event) = self
                .pending
                .iter_mut()
                .rev()
                .find(|event| agui_interrupt(self.after, event.seq))
            {
                event.seq = None;
            }
            self.pending.push_back(AguiEvent {
                kind: "RUN_FINISHED",
                thread_id: self.id.to_string(),
                run_id: self.turn.to_string(),
                body: serde_json::json!({"outcome": {"type": "interrupt", "interrupts": interrupts}}),
                timestamp: None,
                seq: Some(self.after),
                live: false,
            });
            self.ended = true;
        }
    }

    // formal: no decision — Supply the observed Agent identity and durable head to the fragment queue.
    fn queue_live(&mut self, agent: &Agent) {
        self.queue_fragments(
            &agent.id,
            agent.conversation.runtime_generation,
            agent.conversation.active_turn,
            agent.conversation.last_seq,
        );
    }

    // formal: core — Apply the exact legacy turn and committed-message fences. | replay_rules::agui_fragment
    fn queue_fragments(
        &mut self,
        id: &AgentId,
        generation: Option<u64>,
        turn: Option<u64>,
        head: u64,
    ) {
        if !agui_live(self.ended, self.follow) {
            return;
        }
        let Some(watching) = self.watching.as_mut() else {
            return;
        };
        for _ in 0..32 {
            match self
                .held
                .take()
                .map(Ok)
                .unwrap_or_else(|| watching.try_recv())
            {
                Ok(fragment) => {
                    use crate::replay_rules::{
                        agui_fragment, AguiFragment, LiveHeader, LiveKind, LiveSource,
                    };
                    let header = LiveHeader {
                        agent: id.as_str(),
                        generation,
                        turn,
                        head,
                        committed: self.committed_message_seq,
                    };
                    let source = LiveSource {
                        agent: fragment.agent_id.as_str(),
                        generation: fragment.runtime_generation,
                        turn: fragment.turn_sequence,
                        after: fragment.after_seq,
                        kind: match fragment.kind {
                            AgentLiveFragmentKind::Message => LiveKind::Message,
                            AgentLiveFragmentKind::Thought => LiveKind::Thought,
                        },
                    };
                    match agui_fragment(header, source) {
                        AguiFragment::Ignore => continue,
                        AguiFragment::Hold => {
                            self.held = Some(fragment);
                            break;
                        }
                        AguiFragment::Publish => self
                            .pending
                            .push_back(super::super::live::project(fragment)),
                    }
                }
                Err(tokio::sync::broadcast::error::TryRecvError::Lagged(frames)) => {
                    self.pending.push_back(AguiEvent { kind: "STATE_DELTA", thread_id: self.id.to_string(), run_id: self.turn.to_string(),
                        body: serde_json::json!({"delta": [{"op": "replace", "path": "/conversationGap", "value": {"frames": frames}}]}),
                        timestamp: None, seq: None, live: true });
                }
                Err(_) => break,
            }
        }
    }
}
