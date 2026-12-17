use super::*;
use crate::conversation::{may_release_live_event, LiveAudience};
use crate::stream_telemetry::{CloseReason, Contract, ContractKind};
use layer2_core::{
    account_deletion::OpeningAccountStanding,
    sandbox::{AgentEventStreamHeader, AgentEventStreamSnapshot, AgentReadError},
};
use std::future::pending;

impl Following {
    async fn header(
        &self,
        opening: Option<&OpeningAccountStanding>,
    ) -> Result<AgentEventStreamHeader, AgentReadError> {
        if let Some(authorization) = &self.authorization {
            self.state
                .reads
                .current_event_stream_header_with_opening(authorization, opening)
                .await
        } else {
            let agent = self.state.reads.read(&self.caller, &self.id).await?;
            Ok(AgentEventStreamHeader {
                id: agent.id,
                created_at: agent.created_at,
                runtime_generation: agent.conversation.runtime_generation,
                active_turn: agent.conversation.active_turn,
                head: agent.conversation.last_seq,
            })
        }
    }

    async fn page(
        &mut self,
        through: Option<u64>,
        opening: Option<&OpeningAccountStanding>,
    ) -> Result<AgentEventStreamSnapshot, AgentReadError> {
        self.observed_at = tokio::time::Instant::now();
        // The response body can be polled outside the request's durable scope.
        let durable = !self.follow && self.observation.is_none();
        let read = self.read_page(through, opening);
        if durable {
            durable_read_scope(read).await
        } else {
            read.await
        }
    }

    fn read_page<'a>(
        &'a mut self,
        through: Option<u64>,
        opening: Option<&'a OpeningAccountStanding>,
    ) -> futures_util::future::BoxFuture<'a, Result<AgentEventStreamSnapshot, AgentReadError>> {
        // Keep the page read out of the async scope's stack frame.
        Box::pin(async move {
            if let Some(authorization) = &self.authorization {
                self.state
                    .reads
                    .event_stream_page_with_opening(
                        authorization,
                        &mut self.cursor,
                        through,
                        opening,
                    )
                    .await
            } else {
                self.state
                    .reads
                    .owner_event_stream_page(&self.caller, &self.id, &mut self.cursor, through)
                    .await
            }
        })
    }

    pub(super) async fn initialize(
        &mut self,
        resume_turn: bool,
        opening: Option<&OpeningAccountStanding>,
    ) -> Result<(), OpenError> {
        let header = self.observe(true, opening).await?;
        if self.after > header.head {
            self.header = Some(header);
            return Err(AgentReadError::InvalidPage.into());
        }
        if self.run.is_some_and(|run| run == 0 || run > header.head) {
            return Err(OpenError::UnknownRun);
        }
        self.through = (!self.follow).then_some(header.head);
        self.header = Some(header);
        let prefix = self.after.max(self.run.unwrap_or(0).saturating_sub(1));
        let mut found = false;
        let mut terminal = None;
        // Seek using bounded pages. A page that has not reached the requested
        // run coordinate says nothing about whether that run exists.
        while self.cursor.sequence() < prefix {
            let page = self.page(Some(prefix), opening).await?;
            for entry in page.history {
                if let Some(kind) = entry.kind {
                    if let AgentLogKind::TurnStarted { turn_sequence, .. } = kind {
                        self.turn = turn_sequence;
                        found |= self.run == Some(entry.seq) && entry.seq == turn_sequence;
                    }
                    if found && terminal.is_none() && self.run == Some(self.turn) {
                        let closes_turn = match &kind {
                            AgentLogKind::TurnCompleted { turn_sequence }
                            | AgentLogKind::TurnFailed { turn_sequence, .. }
                            | AgentLogKind::TurnInterrupted { turn_sequence } => {
                                *turn_sequence == self.turn
                            }
                            AgentLogKind::Stopped { .. } | AgentLogKind::Deleted => true,
                            _ => false,
                        };
                        if closes_turn {
                            terminal = Some(entry.seq);
                        }
                    }
                    if matches!(kind, AgentLogKind::AgentMessage { .. }) {
                        self.committed_message_seq = entry.seq;
                    }
                    self.approvals.observe(&AgentLogEntry {
                        agent_id: self.id.clone(),
                        seq: entry.seq,
                        appended_at: entry.appended_at,
                        kind,
                    });
                }
            }
        }
        if let Some(turn) = self.run {
            if self.after >= turn && !found {
                return Err(OpenError::UnknownRun);
            }
            if resume_turn {
                if terminal.is_some_and(|last| self.after > last) {
                    return Err(AgentReadError::InvalidPage.into());
                }
                if terminal == Some(self.after) {
                    self.queue_replay_boundary(turn, "terminal");
                    return Ok(());
                }
                if self.header.as_ref().is_some_and(|header| {
                    header.head == self.after && header.active_turn == Some(turn)
                }) && self
                    .approvals
                    .clone()
                    .into_entries()
                    .iter()
                    .any(|entry| matches!(entry.kind, AgentLogKind::ApprovalRequested { .. }))
                {
                    self.queue_replay_boundary(turn, "pending_approval");
                    return Ok(());
                }
            }
            self.turn = turn;
            if self.after >= turn && !resume_turn {
                self.pending.push_back(AguiEvent {
                    kind: "RUN_STARTED",
                    thread_id: self.id.to_string(),
                    run_id: turn.to_string(),
                    body: serde_json::json!({}),
                    timestamp: None,
                    seq: None,
                    live: false,
                });
            } else {
                self.after = prefix;
            }
        }
        self.fill(opening).await
    }

    fn queue_replay_boundary(&mut self, turn: u64, reason: &'static str) {
        self.pending.push_back(AguiEvent {
            kind: "CMA_REPLAY_BOUNDARY",
            thread_id: self.id.to_string(),
            run_id: turn.to_string(),
            body: serde_json::json!({"boundaryCursor": self.after, "reason": reason}),
            timestamp: None,
            seq: None,
            live: false,
        });
        self.ended = true;
    }

    async fn fill(&mut self, opening: Option<&OpeningAccountStanding>) -> Result<(), OpenError> {
        let page = self.page(self.through, opening).await?;
        if self
            .header
            .as_ref()
            .is_some_and(|header| header.created_at != page.created_at)
        {
            return Err(AgentReadError::NotFound.into());
        }
        if self.run.is_some_and(|turn| {
            self.after < turn
                && self.cursor.sequence() >= turn
                && !page.history.iter().any(|entry| {
                    entry.seq == turn
                        && matches!(entry.kind, Some(AgentLogKind::TurnStarted { turn_sequence, .. }) if turn_sequence == turn)
                })
        }) {
            return Err(OpenError::UnknownRun);
        }
        let header = AgentEventStreamHeader {
            id: page.id.clone(),
            created_at: page.created_at.clone(),
            runtime_generation: page.runtime_generation,
            active_turn: page.active_turn,
            head: page.head,
        };
        self.observed_header = Some(header.clone());
        self.header = Some(header);
        self.queue_authorized(page);
        if self.through.is_some_and(|through| self.after >= through) {
            self.ended = true;
        }
        Ok(())
    }

    async fn wait(&mut self) -> Result<(), OpenError> {
        let mut force = false;
        while self.discarded_fragments == 0
            && self
                .held
                .as_ref()
                .is_none_or(|fragment| fragment.after_seq > self.after)
        {
            let deadline = self
                .authorization
                .as_ref()
                .and_then(AgentEventStreamAuthorization::revalidation_deadline);
            let shared = self.observation.is_some();
            tokio::select! {
                biased;
                _ = tokio::time::sleep_until(self.fallback_due), if self.observation.is_none() => {
                    self.fallback_due = tokio::time::Instant::now() + Duration::from_secs(1);
                    break;
                }
                _ = async {
                    if let Some(deadline) = deadline { tokio::time::sleep_until(deadline).await }
                    else { pending::<()>().await }
                } => break,
                value = async {
                    match &mut self.observation { Some(observation) => observation.changed().await, None => pending().await }
                } => {
                    self.observed_header = Some(value?);
                    self.observed_at = tokio::time::Instant::now();
                    break;
                }
                value = async {
                    if shared { return pending().await; }
                    match &mut self.heads { Some(heads) => heads.recv().await, None => pending().await }
                } => { if value.is_err() { self.heads = None; continue; } force = true; break; }
                value = async {
                    if self.held.is_some() { return pending().await; }
                    match &mut self.watching { Some(watching) => watching.recv().await, None => pending().await }
                } => {
                    match value {
                        Ok(fragment) => self.held = Some(fragment),
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(count)) => {
                            self.discarded_fragments += count;
                        }
                        Err(_) => { self.watching = None; continue; }
                    }
                    break;
                }
            }
        }
        let current = self.observe(force, None).await?;
        if self.header.as_ref().is_some_and(|header| {
            header.created_at != current.created_at || current.head < header.head
        }) {
            return Err(AgentReadError::NotFound.into());
        }
        if self.header.as_ref() != Some(&current) || self.after < current.head {
            return self.fill(None).await;
        }
        if self.discarded_fragments > 0 {
            let frames = std::mem::take(&mut self.discarded_fragments);
            self.pending.push_back(AguiEvent {
                kind: "STATE_DELTA", thread_id: self.id.to_string(), run_id: self.turn.to_string(),
                body: serde_json::json!({"delta": [{"op": "replace", "path": "/conversationGap", "value": {"frames": frames}}]}),
                timestamp: None, seq: None, live: true,
            });
        }
        self.queue_fragments(
            &current.id,
            current.runtime_generation,
            current.active_turn,
            current.head,
        );
        Ok(())
    }

    async fn observe(
        &mut self,
        force: bool,
        opening: Option<&OpeningAccountStanding>,
    ) -> Result<AgentEventStreamHeader, AgentReadError> {
        let now = tokio::time::Instant::now();
        if !force && now.duration_since(self.observed_at) < Duration::from_secs(1) {
            if let Some(header) = &self.observed_header {
                return Ok(header.clone());
            }
        }
        let current = self.header(opening).await?;
        self.observed_at = now;
        self.observed_header = Some(current.clone());
        Ok(current)
    }

    async fn validate(&mut self) -> Result<(), AgentReadError> {
        if self
            .observation
            .as_ref()
            .is_some_and(|value| !value.current())
        {
            return Err(AgentReadError::Unavailable("read custody ended".into()));
        }
        if let Some(authorization) = &self.authorization {
            if authorization
                .revalidation_deadline()
                .is_some_and(|deadline| tokio::time::Instant::now() >= deadline)
            {
                return Err(AgentReadError::Forbidden);
            }
            if !self.follow || self.observation.is_some() || !authorization.is_personal_owner() {
                // The fresh release fence also observes the head, so a live
                // batch cannot outlive durable output committed while blocked.
                self.observe(true, None).await?;
            }
        }
        let current = self.observe(false, None).await?;
        if self
            .header
            .as_ref()
            .is_some_and(|header| header.created_at == current.created_at)
        {
            Ok(())
        } else {
            Err(AgentReadError::NotFound)
        }
    }
}

pub(super) enum OpenError {
    Read(AgentReadError),
    UnknownRun,
}

impl From<AgentReadError> for OpenError {
    fn from(error: AgentReadError) -> Self {
        Self::Read(error)
    }
}

pub(super) fn response(open: Following) -> Response {
    let contract = Contract::new(ContractKind::Agui);
    let evidence = contract.clone();
    let stream = stream::unfold(open, move |mut open| {
        let evidence = evidence.clone();
        async move {
            loop {
                if let Err(error) = open.prepare_shared_frame() {
                    evidence.record(CloseReason::read(&error));
                    return Some(interrupted(open));
                }
                if let Some(event) = open.pending.pop_front() {
                    if let Err(error) = open.validate().await {
                        evidence.record(CloseReason::read(&error));
                        if authority_lost(&error) {
                            return None;
                        }
                        return Some(interrupted(open));
                    }
                    if event.live && open.header != open.observed_header {
                        // Time-based observation also detects batches held under
                        // backpressure. Discard once, then catch up before the gap.
                        open.discarded_fragments += 1 + open.pending.len() as u64;
                        open.pending.clear();
                        continue;
                    }
                    let audience = open
                        .authorization
                        .as_ref()
                        .map_or(LiveAudience::VerifiedPersonalRead, LiveAudience::Resource);
                    let kind = (event.kind == "REASONING_MESSAGE_CONTENT")
                        .then_some(AgentLiveFragmentKind::Thought);
                    if !may_release_live_event(audience, kind) {
                        continue;
                    }
                    if matches!(event.kind, "RUN_FINISHED" | "RUN_ERROR") {
                        evidence.terminal_frame();
                    }
                    if let (Some(turn), Some(sequence)) = (open.run, event.seq) {
                        tracing::debug!(
                            turn_id = turn,
                            sequence,
                            seq_no = sequence.saturating_sub(turn - 1),
                            head_lag = open
                                .header
                                .as_ref()
                                .map(|header| header.head.saturating_sub(sequence)),
                            terminal = matches!(event.kind, "RUN_FINISHED" | "RUN_ERROR"),
                            "Delivered durable turn replay event"
                        );
                    }
                    return Some((Ok::<_, std::io::Error>(event.sse()), open));
                }
                if open.ended {
                    evidence.replay_complete(!open.follow);
                    return None;
                }
                if !open.replay_queue.empty() {
                    continue;
                }
                let poll = Poll::new(Kind::Agui);
                let result = if open
                    .header
                    .as_ref()
                    .is_some_and(|header| open.after < header.head)
                {
                    open.fill(None).await
                } else {
                    open.wait().await
                };
                if let Err(error) = result {
                    evidence.record(match &error {
                        OpenError::Read(error) => CloseReason::read(error),
                        OpenError::UnknownRun => CloseReason::ServerError,
                    });
                    if matches!(error, OpenError::Read(ref error) if authority_lost(error)) {
                        return None;
                    }
                    return Some(interrupted(open));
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

fn authority_lost(error: &AgentReadError) -> bool {
    use layer2_core::resource_access::{
        MembershipError, ResourceAccessError, ResourceAccessStoreError,
    };
    matches!(
        error,
        AgentReadError::Forbidden
            | AgentReadError::NotFound
            | AgentReadError::Access(ResourceAccessError::Access(_))
            | AgentReadError::Access(ResourceAccessError::Store(
                ResourceAccessStoreError::NotFound | ResourceAccessStoreError::Conflict
            ))
            | AgentReadError::Access(ResourceAccessError::Membership(
                MembershipError::NotMember | MembershipError::InvalidEvidence
            ))
    )
}

fn interrupted(
    mut open: Following,
) -> (
    Result<axum::response::sse::Event, std::io::Error>,
    Following,
) {
    open.pending.clear();
    open.ended = true;
    // A failed read is a broken transport, never an Agent outcome. Error the
    // body so finite readers cannot accept a partial successful replay.
    (Err(std::io::Error::other("history read interrupted")), open)
}
