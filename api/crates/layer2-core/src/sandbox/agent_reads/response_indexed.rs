//! An indexed observation cannot escape its original authority or IO deadline.
use super::*;
use crate::sandbox::agent_io::CommandOutputBinding;
use crate::sandbox::agent_output_index::{AgentOutputChange, AgentToolOutputState};
use crate::sandbox::store::indexed::{AgentOutputMetadata, AgentOutputReader};
use crate::sandbox::store::{AgentResponseCapture, AgentResponseLogStore};
use cma_conversation_domain::output_evidence::{
    has_open_message, matches_open_message, output_counters_continue,
};
use cma_conversation_domain::output_pages::{
    output_points_match, valid_output_change_coverage, valid_output_change_row,
    valid_output_page_bound, valid_output_point_references, valid_output_source_coverage,
    valid_output_source_row, OutputPageKind,
};
use std::{future::Future, pin::Pin};

#[path = "response_indexed_validation.rs"]
mod validation;

#[derive(Clone, Copy)]
pub(in crate::sandbox::agent_reads) enum OutputCapture {
    Exact(Option<[u8; 32]>),
    Live { key: [u8; 32], opening: bool },
}

impl OutputCapture {
    pub(in crate::sandbox::agent_reads) fn key(self) -> Option<[u8; 32]> {
        match self {
            Self::Exact(key) => key,
            Self::Live { key, .. } => Some(key),
        }
    }

    fn opening(self) -> bool {
        matches!(self, Self::Live { opening: true, .. })
    }

    pub(in crate::sandbox::agent_reads) fn allows_advance(self) -> bool {
        matches!(self, Self::Live { .. })
    }

    pub(in crate::sandbox::agent_reads) async fn open<'a>(
        self,
        store: &'a dyn AgentResponseLogStore,
        agent: &Agent,
        turn: Option<u64>,
        binding: Option<&CommandOutputBinding>,
    ) -> Result<Option<AgentResponseCapture<Box<dyn AgentOutputReader + 'a>>>, SandboxStoreError>
    {
        if let Some(binding) = binding {
            return store
                .agent_bound_output_capture(agent, binding, self.allows_advance())
                .await;
        }
        match self {
            Self::Exact(_) => Ok(store
                .agent_output_reader(agent, turn)
                .await?
                .map(AgentResponseCapture::exact)),
            Self::Live { .. } => store.agent_output_capture(agent, turn).await,
        }
    }
}

pub struct AgentOutputObservation<'a> {
    reader: Box<dyn AgentOutputReader + 'a>,
    view: ResponseLogView,
}

impl AgentOutputObservation<'_> {
    pub fn metadata(&self) -> &AgentOutputMetadata {
        self.reader.metadata()
    }
    pub fn includes_tool_output(&self) -> bool {
        self.view.includes_tools()
    }

    pub async fn open_message(&mut self) -> Result<String, AgentReadError> {
        let index = self
            .metadata()
            .index
            .as_ref()
            .ok_or_else(|| corrupt("missing turn"))?;
        let text = index.totals.text;
        if !has_open_message(self.metadata().active_turn, index.turn_sequence, text) {
            return Err(corrupt("output turn has no open message"));
        }
        let content = self.reader.open_message().await.map_err(log_store_error)?;
        if !matches_open_message(text, content.len()) {
            return Err(corrupt("open message does not match its certified extent"));
        }
        Ok(content)
    }
    pub async fn changes(
        &mut self,
        from: u64,
        limit: u16,
    ) -> Result<Vec<AgentOutputChange>, AgentReadError> {
        if !valid_output_page_bound(OutputPageKind::Changes, limit) {
            return Err(corrupt("invalid output page bound"));
        }
        let result = self
            .reader
            .changes(from, limit)
            .await
            .map_err(log_store_error)?;
        let index = self
            .metadata()
            .index
            .as_ref()
            .ok_or_else(|| corrupt("output page has no turn"))?;
        if !valid_output_change_coverage(index.changes, from, limit, result.len()) {
            return Err(corrupt("output page has incomplete coverage"));
        }
        for (offset, change) in result.iter().enumerate() {
            validation::change(change, index)?;
            let same_turn = change.turn_sequence == index.turn_sequence;
            if !valid_output_change_row(from, offset as u64, change.ordinal, same_turn) {
                return Err(corrupt(
                    "output change does not match its certified interval",
                ));
            }
        }
        if result
            .windows(2)
            .any(|pair| !output_counters_continue(pair[0].after, pair[1].before))
        {
            return Err(corrupt("output page counters are not consecutive"));
        }
        Ok(result)
    }
    pub async fn tool(&mut self, call: &str) -> Result<AgentToolOutputState, AgentReadError> {
        let value = self.reader.tool(call).await.map_err(log_store_error)?;
        validation::tool(
            &value,
            call,
            self.metadata()
                .index
                .as_ref()
                .ok_or_else(|| corrupt("tool has no turn"))?,
        )?;
        Ok(value)
    }
    pub async fn points(
        &mut self,
        sequences: &[u64],
    ) -> Result<Vec<AgentVisibleLogEntry>, AgentReadError> {
        Ok(self
            .original_points(sequences)
            .await?
            .into_iter()
            .map(|row| AgentVisibleLogEntry::from_response_entry(row, self.view))
            .collect())
    }

    pub async fn tool_points(
        &mut self,
        tool: &AgentToolOutputState,
    ) -> Result<Vec<AgentVisibleLogEntry>, AgentReadError> {
        let mut sequences = vec![tool.start_sequence];
        sequences.extend(
            [tool.output_sequence, tool.terminal_sequence]
                .into_iter()
                .flatten(),
        );
        sequences.sort_unstable();
        sequences.dedup();
        let rows = self.original_points(&sequences).await?;
        validation::tool_points(tool, &rows)?;
        Ok(rows
            .into_iter()
            .map(|row| AgentVisibleLogEntry::from_response_entry(row, self.view))
            .collect())
    }

    async fn original_points(
        &mut self,
        sequences: &[u64],
    ) -> Result<Vec<AgentLogEntry>, AgentReadError> {
        if !valid_output_point_references(sequences) {
            return Err(corrupt("invalid original output references"));
        }
        let rows = self
            .reader
            .points(sequences)
            .await
            .map_err(log_store_error)?;
        let metadata = self.metadata();
        let returned: Vec<_> = rows.iter().map(|row| row.seq).collect();
        let same_agent = rows.iter().all(|row| row.agent_id == metadata.agent_id);
        if !output_points_match(sequences, &returned, same_agent, metadata.through) {
            return Err(corrupt(
                "original output points do not match their references",
            ));
        }
        for row in &rows {
            validation::point(self.metadata(), row)?;
        }
        Ok(rows)
    }
    pub async fn source_page(
        &mut self,
        after: u64,
        limit: u16,
    ) -> Result<Vec<AgentVisibleLogEntry>, AgentReadError> {
        if !valid_output_page_bound(OutputPageKind::Source, limit) {
            return Err(corrupt("invalid original source page bound"));
        }
        let rows = self
            .reader
            .source_page(after, limit)
            .await
            .map_err(log_store_error)?;
        let index = self
            .metadata()
            .index
            .as_ref()
            .ok_or_else(|| corrupt("source page has no turn"))?;
        let (turn, through) = (index.turn_sequence, index.through_sequence);
        let agent_id = &self.metadata().agent_id;
        if !valid_output_source_coverage(turn, through, after, limit, rows.len())
            || rows.iter().enumerate().any(|(offset, row)| {
                let same_agent = &row.agent_id == agent_id;
                !valid_output_source_row(after, offset as u64, row.seq, same_agent)
            })
        {
            return Err(corrupt("original source page is not consecutive"));
        }
        for row in &rows {
            validation::point(self.metadata(), row)?;
        }
        Ok(rows
            .into_iter()
            .map(|row| AgentVisibleLogEntry::from_response_entry(row, self.view))
            .collect())
    }
}

pub type OutputReadFuture<'a, T> =
    Pin<Box<dyn Future<Output = Result<T, AgentReadError>> + Send + 'a>>;

impl AgentReadService {
    /// Personal compatibility reads retain their actual authenticated caller.
    /// They neither synthesize a resource credential nor create a shared grant.
    pub async fn with_owned_output_observation<T: Send, F>(
        &self,
        caller: &Caller,
        id: &AgentId,
        turn: u64,
        operation: F,
    ) -> Result<Option<T>, AgentReadError>
    where
        F: Send + for<'a, 'b> FnOnce(&'a mut AgentOutputObservation<'b>) -> OutputReadFuture<'a, T>,
    {
        require(caller)?;
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(15);
        let original = tokio::time::timeout_at(deadline, self.owned_lineage(caller, id))
            .await
            .map_err(|_| AgentReadError::Unavailable("output authorization timed out".into()))??;
        let result = tokio::time::timeout_at(deadline, async {
            let Some(store) = &self.response_logs else {
                return Ok(None);
            };
            let Some(reader) = store
                .agent_output_reader(&original.agent, Some(turn))
                .await
                .map_err(log_store_error)?
            else {
                return Ok(None);
            };
            validation::metadata(reader.metadata(), &original.agent, Some(turn))?;
            let mut observation = AgentOutputObservation {
                reader,
                view: ResponseLogView::Personal,
            };
            operation(&mut observation).await.map(Some)
        })
        .await
        .map_err(|_| AgentReadError::Unavailable("output read timed out".into()))?;
        let current = tokio::time::timeout_at(deadline, self.owned_lineage(caller, id))
            .await
            .map_err(|_| AgentReadError::Unavailable("output release timed out".into()))??;
        if current.agent.created_at != original.agent.created_at
            || current.sandbox.id != original.sandbox.id
            || current.sandbox.created_at != original.sandbox.created_at
            || current.workspace.id != original.workspace.id
            || current.workspace.created_at != original.workspace.created_at
            || current.worktree.id != original.worktree.id
        {
            return Err(AgentReadError::NotFound);
        }
        result
    }
    pub async fn output_is_indexed(
        &self,
        authorization: &AgentEventStreamAuthorization,
    ) -> Result<bool, AgentReadError> {
        let result = authorization
            .bounded(async {
                let current = self.current_event_stream_snapshot(authorization).await?;
                let agent = current
                    .lineage
                    .agent
                    .ok_or_else(|| corrupt("authorized output has no Agent"))?;
                match &self.response_logs {
                    Some(store) => store
                        .agent_output_available(&agent)
                        .await
                        .map_err(log_store_error),
                    None => Ok(false),
                }
            })
            .await;
        self.validate_event_stream(authorization).await?;
        result
    }
    /// Runs all indexed probes/points for one page or bounded result inside one
    /// IO deadline. The store snapshot is dropped before releasing the result.
    pub async fn with_output_observation<T: Send, F>(
        &self,
        authorization: &AgentEventStreamAuthorization,
        turn: Option<u64>,
        operation: F,
    ) -> Result<Option<T>, AgentReadError>
    where
        F: Send + for<'a, 'b> FnOnce(&'a mut AgentOutputObservation<'b>) -> OutputReadFuture<'a, T>,
    {
        self.with_bound_output_observation(authorization, turn, None, operation)
            .await
    }

    pub async fn with_bound_output_observation<T: Send, F>(
        &self,
        authorization: &AgentEventStreamAuthorization,
        turn: Option<u64>,
        binding: Option<&CommandOutputBinding>,
        operation: F,
    ) -> Result<Option<T>, AgentReadError>
    where
        F: Send + for<'a, 'b> FnOnce(&'a mut AgentOutputObservation<'b>) -> OutputReadFuture<'a, T>,
    {
        let result = authorization
            .bounded(async {
                let current = self.current_event_stream_snapshot(authorization).await?;
                let agent = current
                    .lineage
                    .agent
                    .ok_or_else(|| corrupt("authorized output has no Agent"))?;
                self.read_output_observation(
                    &agent,
                    turn,
                    if binding.is_some() {
                        authorization.bound_response_view()
                    } else {
                        ResponseLogView::from_personal(authorization.is_personal_owner())
                    },
                    OutputCapture::Exact(None),
                    binding,
                    operation,
                )
                .await
            })
            .await;
        // Fence failures too: a private dependency outcome never bypasses a
        // revocation or renews authority acquired by the original request.
        self.validate_event_stream(authorization).await?;
        result
    }

    pub(super) async fn read_output_observation<T: Send, F>(
        &self,
        agent: &Agent,
        turn: Option<u64>,
        view: ResponseLogView,
        mode: OutputCapture,
        binding: Option<&CommandOutputBinding>,
        operation: F,
    ) -> Result<Option<T>, AgentReadError>
    where
        F: Send + for<'a, 'b> FnOnce(&'a mut AgentOutputObservation<'b>) -> OutputReadFuture<'a, T>,
    {
        let Some(store) = &self.response_logs else {
            return Ok(None);
        };
        let flight = match (&self.observation, binding, mode.key()) {
            // Without an exact operation key the memo may need to open a
            // second snapshot during projection.
            (Some(service), None, _) | (Some(service), Some(_), Some(_)) => service
                .output_flight(agent, turn, mode.opening())
                .await
                .inspect_err(|_| Branch::Generation.record())
                .map_err(log_store_error)?,
            _ => None,
        };
        if let Some(flight) = &flight {
            let Some(capture) = super::super::output_memo::MemoReader::open(
                store.as_ref(),
                agent,
                turn,
                flight,
                mode,
                binding,
            )
            .await
            .inspect_err(|_| Branch::MemoOpen.record())?
            else {
                return Ok(None);
            };
            let captured = capture.advanced.as_ref().unwrap_or(agent);
            validation::metadata(capture.source.metadata(), captured, turn)?;
            let commit = capture.advanced.is_none().then(|| capture.source.commit());
            let mut observation = AgentOutputObservation {
                reader: Box::new(capture.source),
                view,
            };
            let result = operation(&mut observation)
                .await
                .inspect_err(|_| Branch::OutputRead.record())?;
            if let Some(commit) = commit {
                commit(flight);
            }
            return Ok(Some(result));
        }
        let Some(capture) = mode
            .open(store.as_ref(), agent, turn, binding)
            .await
            .inspect_err(|_| Branch::DirectOpen.record())
            .map_err(capture_open_error)?
        else {
            return Ok(None);
        };
        let captured = capture.advanced.as_ref().unwrap_or(agent);
        validation::metadata(capture.source.metadata(), captured, turn)?;
        let mut observation = AgentOutputObservation {
            reader: capture.source,
            view,
        };
        operation(&mut observation)
            .await
            .inspect_err(|_| Branch::OutputRead.record())
            .map(Some)
    }
}
