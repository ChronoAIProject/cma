use super::*;
use crate::replay_rules::{
    agui_cache, agui_incarnation, agui_initial_read, agui_missing, agui_page_scope, agui_refresh,
    agui_release, agui_resume_turn, agui_terminal, agui_turn_start, agui_validation, AguiEnd,
    AguiInitialRead, AguiRefresh, AguiRelease, AguiResume, AguiValidation, StreamHead,
};
use crate::stream_telemetry::{CloseReason, Contract, ContractKind};
use layer2_core::{
    account_deletion::OpeningAccountStanding,
    sandbox::{AgentEventStreamHeader, AgentEventStreamSnapshot, AgentReadError},
};
use std::future::pending;

// formal: no decision — Borrow the complete stored header for the release rules.
fn stream_head(header: &AgentEventStreamHeader) -> StreamHead<'_> {
    StreamHead {
        agent: header.id.as_str(),
        created: &header.created_at,
        generation: header.runtime_generation,
        turn: header.active_turn,
        head: header.head,
    }
}

impl Following {
    // formal: core — Read the header through the original authorized or personal reader. | replay_rules::agui_grant
    async fn header(
        &self,
        opening: Option<&OpeningAccountStanding>,
    ) -> Result<AgentEventStreamHeader, AgentReadError> {
        if agui_grant(false, self.authorization.as_ref()) == AguiGrant::Reuse {
            let authorization = self.authorization.as_ref().expect("retained authorization");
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

    // formal: core — Use the durable scope only for the selected finite page path. | replay_rules::agui_page_scope
    async fn page(
        &mut self,
        through: Option<u64>,
        opening: Option<&OpeningAccountStanding>,
    ) -> Result<AgentEventStreamSnapshot, AgentReadError> {
        self.observed_at = tokio::time::Instant::now();
        // The response body can be polled outside the request's durable scope.
        let durable = agui_page_scope(self.follow, self.observation.is_some());
        let read = self.read_page(through, opening);
        if durable {
            durable_read_scope(read).await
        } else {
            read.await
        }
    }

    // formal: core — Retain the exact authority and bounded cursor during the page read. | replay_rules::agui_grant
    fn read_page<'a>(
        &'a mut self,
        through: Option<u64>,
        opening: Option<&'a OpeningAccountStanding>,
    ) -> futures_util::future::BoxFuture<'a, Result<AgentEventStreamSnapshot, AgentReadError>> {
        // Keep the page read out of the async scope's stack frame.
        Box::pin(async move {
            if agui_grant(false, self.authorization.as_ref()) == AguiGrant::Reuse {
                let authorization = self.authorization.as_ref().expect("retained authorization");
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

    // formal: core — Seek to the selected run and stop at its own first terminal or pending approval. | replay_rules::agui_initial_read
    pub(super) async fn initialize(
        &mut self,
        resume_turn: bool,
        opening: Option<&OpeningAccountStanding>,
    ) -> Result<(), OpenError> {
        let header = self.observe(true, opening).await?;
        let prefix = match agui_initial_read(self.after, self.run, header.head, self.follow) {
            AguiInitialRead::BeyondHead => {
                self.header = Some(header);
                return Err(AgentReadError::InvalidPage.into());
            }
            AguiInitialRead::MissingRun => return Err(OpenError::UnknownRun),
            AguiInitialRead::Seek { prefix, through } => {
                self.through = through;
                self.header = Some(header);
                prefix
            }
        };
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
                        found |= agui_turn_start(self.run, entry.seq, Some(turn_sequence));
                    }
                    let end = match &kind {
                        AgentLogKind::TurnCompleted { turn_sequence } => {
                            AguiEnd::Completed(*turn_sequence)
                        }
                        AgentLogKind::TurnFailed { turn_sequence, .. } => {
                            AguiEnd::Failed(*turn_sequence)
                        }
                        AgentLogKind::TurnInterrupted { turn_sequence } => {
                            AguiEnd::Interrupted(*turn_sequence)
                        }
                        AgentLogKind::Stopped { .. } => AguiEnd::Stopped,
                        AgentLogKind::Deleted => AguiEnd::Deleted,
                        _ => AguiEnd::Other,
                    };
                    if agui_terminal(self.run, self.turn, found, terminal, end) {
                        terminal = Some(entry.seq);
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
            let header = self.header.as_ref();
            let approvals = self.approvals.clone().into_entries().len();
            let resume = agui_resume_turn(
                turn,
                self.after,
                found,
                resume_turn,
                terminal,
                header.map(|header| header.head),
                header.and_then(|header| header.active_turn),
                approvals,
            );
            match resume {
                AguiResume::Unknown => return Err(OpenError::UnknownRun),
                AguiResume::InvalidPage => return Err(AgentReadError::InvalidPage.into()),
                AguiResume::Terminal => {
                    self.queue_replay_boundary(turn, "terminal");
                    return Ok(());
                }
                AguiResume::Pending => {
                    self.queue_replay_boundary(turn, "pending_approval");
                    return Ok(());
                }
                AguiResume::Submitted | AguiResume::Continue => {}
            }
            self.turn = turn;
            if resume == AguiResume::Submitted {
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

    // formal: no decision — Carry the selected boundary reason and cursor to the final event.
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

    // formal: core — Apply the same incarnation and exact starting coordinate before admission. | replay_rules::agui_missing
    async fn fill(&mut self, opening: Option<&OpeningAccountStanding>) -> Result<(), OpenError> {
        let page = self.page(self.through, opening).await?;
        if let Some(header) = &self.header {
            if !agui_incarnation(Some(&header.created_at), &page.created_at) {
                return Err(AgentReadError::NotFound.into());
            }
        }
        let found = page.history.iter().any(|entry| {
            let started = match &entry.kind {
                Some(AgentLogKind::TurnStarted { turn_sequence, .. }) => Some(*turn_sequence),
                _ => None,
            };
            agui_turn_start(self.run, entry.seq, started)
        });
        if agui_missing(self.run, self.after, self.cursor.sequence(), found) {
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
        if self
            .through
            .is_some_and(|through| crate::replay_rules::stream_ended(false, self.after, through))
        {
            self.ended = true;
        }
        Ok(())
    }

    // formal: core — Apply the header refresh plan after the first wake. | replay_rules::agui_refresh
    async fn wait(&mut self) -> Result<(), OpenError> {
        let mut force = false;
        while crate::replay_rules::wait_for_live(
            false,
            self.discarded_fragments,
            0,
            self.held.as_ref().map(|fragment| fragment.after_seq),
            self.after,
        ) {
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
        match agui_refresh(
            self.header.as_ref().map(stream_head),
            stream_head(&current),
            self.after,
        ) {
            AguiRefresh::Lost => return Err(AgentReadError::NotFound.into()),
            AguiRefresh::CatchUp => return self.fill(None).await,
            AguiRefresh::Current => {}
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

    // formal: core — Use the cached header only within the original observation interval. | replay_rules::agui_cache
    async fn observe(
        &mut self,
        force: bool,
        opening: Option<&OpeningAccountStanding>,
    ) -> Result<AgentEventStreamHeader, AgentReadError> {
        let now = tokio::time::Instant::now();
        if agui_cache(
            force,
            now.duration_since(self.observed_at).as_nanos(),
            self.observed_header.is_some(),
        ) {
            if let Some(header) = &self.observed_header {
                return Ok(header.clone());
            }
        }
        let current = self.header(opening).await?;
        self.observed_at = now;
        self.observed_header = Some(current.clone());
        Ok(current)
    }

    // formal: core — Check custody and expiry before observing the current authorized header. | replay_rules::agui_validation
    async fn validate(&mut self) -> Result<(), AgentReadError> {
        let observation = self.observation.as_ref().map(|value| value.current());
        let grant = self
            .authorization
            .as_ref()
            .map(AgentEventStreamAuthorization::is_personal_owner);
        let expiry = self
            .authorization
            .as_ref()
            .and_then(AgentEventStreamAuthorization::revalidation_deadline)
            .map(|deadline| {
                deadline
                    .saturating_duration_since(tokio::time::Instant::now())
                    .as_nanos()
            });
        match agui_validation(observation, grant, expiry, self.follow) {
            AguiValidation::CustodyEnded => {
                return Err(AgentReadError::Unavailable("read custody ended".into()))
            }
            AguiValidation::Expired => return Err(AgentReadError::Forbidden),
            AguiValidation::Fresh => {
                self.observe(true, None).await?;
            }
            AguiValidation::Cached => {}
        }
        let current = self.observe(false, None).await?;
        if agui_incarnation(
            self.header
                .as_ref()
                .map(|header| header.created_at.as_str()),
            &current.created_at,
        ) {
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
    // formal: no decision — Preserve the original read failure.
    fn from(error: AgentReadError) -> Self {
        Self::Read(error)
    }
}

// formal: core — Apply the release plan to the observed header and the original audience. | replay_rules::agui_release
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
                    let personal = open
                        .authorization
                        .as_ref()
                        .is_none_or(AgentEventStreamAuthorization::is_personal_owner);
                    match agui_release(
                        event.live,
                        open.header.as_ref().map(stream_head),
                        open.observed_header.as_ref().map(stream_head),
                        event.kind,
                        personal,
                    ) {
                        AguiRelease::LoseBatch => {
                            open.discarded_fragments += 1 + open.pending.len() as u64;
                            open.pending.clear();
                            continue;
                        }
                        AguiRelease::Suppress => continue,
                        AguiRelease::Deliver => {}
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

// formal: core — Stop delivery when the observed authority or membership is lost. | replay_rules::run_authority_lost
fn authority_lost(error: &AgentReadError) -> bool {
    use crate::replay_rules::{run_authority_lost, RunReadFailure};
    use layer2_core::resource_access::{
        MembershipError, ResourceAccessError, ResourceAccessStoreError,
    };
    let fault = match error {
        AgentReadError::Forbidden => RunReadFailure::Forbidden,
        AgentReadError::NotFound => RunReadFailure::Missing,
        AgentReadError::Access(ResourceAccessError::Access(_)) => RunReadFailure::Access,
        AgentReadError::Access(ResourceAccessError::Store(ResourceAccessStoreError::NotFound)) => {
            RunReadFailure::StoreMissing
        }
        AgentReadError::Access(ResourceAccessError::Store(ResourceAccessStoreError::Conflict)) => {
            RunReadFailure::StoreConflict
        }
        AgentReadError::Access(ResourceAccessError::Membership(MembershipError::NotMember)) => {
            RunReadFailure::MembershipMissing
        }
        AgentReadError::Access(ResourceAccessError::Membership(
            MembershipError::InvalidEvidence,
        )) => RunReadFailure::InvalidEvidence,
        _ => RunReadFailure::Other,
    };
    run_authority_lost(fault)
}

// formal: no decision — Clear pending output and return the fixed transport failure.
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
