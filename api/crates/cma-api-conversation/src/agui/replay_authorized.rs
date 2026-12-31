use super::*;
use crate::DelegatedCredential;
use layer2_core::{account_deletion::OpeningAccountStanding, sandbox::AgentEventStreamSnapshot};

#[derive(Default)]
pub(super) struct OpeningAuth {
    pub(super) standing: Option<OpeningAccountStanding>,
    pub(super) authorized: Option<AgentEventStreamAuthorization>,
}

// formal: no decision — Supply the original resource and run with an empty opening grant.
pub(super) async fn open(
    state: AgentConversationState,
    resource: AuthenticatedResourceCaller,
    id: AgentId,
    after: u64,
    follow: bool,
    run: Option<u64>,
    watching: Option<AgentLiveSubscription>,
) -> Response {
    open_with_auth(
        state,
        resource,
        OpeningAuth::default(),
        id,
        after,
        follow,
        run,
        watching,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
// formal: core — Select the bounded implementation or the original resource replay. | replay_rules::agui_path
pub(super) async fn open_with_auth(
    state: AgentConversationState,
    resource: AuthenticatedResourceCaller,
    opening: OpeningAuth,
    id: AgentId,
    after: u64,
    follow: bool,
    run: Option<u64>,
    watching: Option<AgentLiveSubscription>,
) -> Response {
    let run = match agui_path(state.bounded_replay, run) {
        AguiPath::Legacy => {
            return legacy::authorized::open(state, resource, id, after, follow, run, watching)
                .await
        }
        AguiPath::Bounded => None,
        AguiPath::Submitted(sequence) => Some(ReplayRun::submitted(sequence)),
    };
    open_bounded(state, resource, opening, id, after, follow, run, watching).await
}

#[allow(clippy::too_many_arguments)]
// formal: core — Use the read service’s request-bound grant or request a fresh grant before opening the selected stream. | replay_rules::agui_grant
pub(super) async fn open_bounded(
    state: AgentConversationState,
    resource: AuthenticatedResourceCaller,
    opening: OpeningAuth,
    id: AgentId,
    after: u64,
    follow: bool,
    run: Option<ReplayRun>,
    watching: Option<AgentLiveSubscription>,
) -> Response {
    let matched = opening
        .authorized
        .filter(|auth| auth.matches_request(&resource.context, &id));
    let authorization = match agui_grant(true, matched.as_ref()) {
        AguiGrant::Reuse => matched.expect("matched authorization"),
        AguiGrant::Request => match state
            .reads
            .authorize_event_stream_with_opening_standing(
                &resource.context,
                resource.credential.as_ref().map(DelegatedCredential::value),
                &id,
                opening.standing.as_ref(),
            )
            .await
        {
            Ok(value) => value,
            Err(error) => return read_failure(error, "thread_not_found"),
        },
        AguiGrant::Owner => unreachable!("resource opening requires resource authority"),
    };
    begin(
        state,
        (resource.context.caller, Some(authorization)),
        opening.standing.as_ref(),
        id,
        after,
        follow,
        run,
        watching,
    )
    .await
}

impl Following {
    #[cfg(test)]
    pub(super) fn interrupt_pending(&mut self, agent: &Agent, history: &[AgentLogEntry]) {
        if self.ended
            || self.run.is_none()
            || self.run != agent.conversation.active_turn
            || agent.status != AgentStatus::WaitingApproval
        {
            return;
        }
        self.interrupt_current(agent.conversation.active_turn, history);
    }

    // formal: core — Project only the current pending approvals to the selected run. | replay_rules::current_run
    pub(super) fn interrupt_current(
        &mut self,
        active_turn: Option<u64>,
        history: &[AgentLogEntry],
    ) {
        if !crate::replay_rules::current_run(self.ended, self.run, active_turn) {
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
        if crate::replay_rules::live_batch_validation(false, interrupts.len()) {
            // Complete this committed-state projection at the current head, never an old request.
            if let Some(event) = self
                .pending
                .iter_mut()
                .rev()
                .find(|event| crate::replay_rules::agui_interrupt(self.after, event.seq))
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

    #[cfg(test)]
    pub(super) fn queue_live(&mut self, agent: &Agent) {
        self.queue_fragments(
            &agent.id,
            agent.conversation.runtime_generation,
            agent.conversation.active_turn,
            agent.conversation.last_seq,
        );
    }

    // formal: core — Admit only later rows and release current pending state before live fragments. | replay_rules::agui_source | replay_rules::live_tail_ready
    pub(super) fn queue_authorized(&mut self, snapshot: AgentEventStreamSnapshot) {
        if self.observation.is_some() {
            self.replay_queue.sources.extend(
                snapshot
                    .history
                    .into_iter()
                    .filter(|entry| crate::replay_rules::agui_source(self.after, entry.seq)),
            );
            return;
        }
        for entry in snapshot.history {
            if self.ended {
                break;
            }
            if !crate::replay_rules::agui_source(self.after, entry.seq) {
                continue;
            }
            if let Some(kind) = entry.kind {
                self.queue(&[AgentLogEntry {
                    agent_id: snapshot.id.clone(),
                    seq: entry.seq,
                    appended_at: entry.appended_at,
                    kind,
                }]);
                replay_queue::retain_output_discovery(
                    &mut self.pending,
                    entry.seq,
                    entry.retained_output,
                );
            } else {
                self.after = entry.seq;
                self.pending.push_back(AguiEvent {
                    kind: "STATE_DELTA",
                    thread_id: snapshot.id.to_string(),
                    run_id: self.turn.to_string(),
                    body: serde_json::json!({"delta": []}),
                    timestamp: Some(entry.appended_at),
                    seq: Some(entry.seq),
                    live: false,
                });
            }
        }
        if crate::replay_rules::live_tail_ready(true, self.after, snapshot.head) {
            let pending = self.approvals.clone().into_entries();
            self.interrupt_current(snapshot.active_turn, &pending);
            if self.pending.is_empty() {
                self.queue_fragments(
                    &snapshot.id,
                    snapshot.runtime_generation,
                    snapshot.active_turn,
                    snapshot.head,
                );
            }
        }
    }
}
