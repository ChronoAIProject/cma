//! One captured snapshot per bounded output observation; never a history fold.
use super::*;
use crate::segment_indexed_capture::rules::{
    bound_turn, capture_head_regressed, capture_interval, capture_published_text,
    capture_text_matches, capture_text_read, checkpoint_gate, tool_identity, CapturedAnchor,
    CheckpointAnchor, CheckpointRejection,
};
use crate::segment_response_advance::{history_proves_advance, rules::head_incompatible};
use crate::segment_source_points::rules::{point_page, PointPage};
use layer2_core::dependency_diagnostics::response_integrity::Branch;
use layer2_core::sandbox::{
    agent_output_index::{AgentOutputChange, AgentToolOutputState},
    store::{
        indexed::{
            AgentOutputMetadata, AgentOutputReader, OUTPUT_PAGE_CHANGES, OUTPUT_PAGE_POINTS,
        },
        AgentMessageCheckpoint,
    },
    AgentLogEntry,
};
use mongodb::{
    bson::{doc, Bson},
    options::ReadConcern,
    ClientSession,
};

mod output;
mod points;
mod turn;

struct Reader<P: ReadPort> {
    store: P,
    session: ClientSession,
    captured: P::IndexedCapture,
    metadata: AgentOutputMetadata,
    message_checkpoint: Option<Bson>,
}

// formal: core — Accept only a valid checkpoint whose own anchor equals the captured one. | segment_indexed_capture::rules::checkpoint_gate
fn retained_checkpoint_gate(
    retained: &AgentMessageCheckpoint,
    captured: CapturedAnchor<'_>,
) -> Result<(), CheckpointRejection<SandboxStoreError>> {
    checkpoint_gate(
        retained.validate(),
        captured,
        CheckpointAnchor {
            through: retained.after_seq,
            active_turn: retained.active_turn,
            generation: retained.runtime_generation,
            conversation: &retained.native_conversation_id,
        },
    )
}

// formal: core — Open one snapshot and follow the bounded rows from the requested to the captured head. The Conversation Domain capture rules prove the advance. | segment_indexed_capture::rules::capture_interval
pub(super) async fn open<'a, P: ReadPort + 'a>(
    store: P,
    agent: &Agent,
    turn: Option<u64>,
    allow_advance: bool,
    binding: Option<&CommandOutputBinding>,
) -> Result<Option<AgentResponseCapture<Box<dyn AgentOutputReader + 'a>>>, SandboxStoreError> {
    let mut session = store
        .client()
        .start_session()
        .snapshot(true)
        .await
        .map_err(driver)?;
    let mut row = store
        .agents()
        .find_one(doc! {"_id":agent.id.as_str()})
        .read_concern(ReadConcern::snapshot())
        .session(&mut session)
        .await
        .map_err(driver)?
        .ok_or(SandboxStoreError::NotFound)?;
    let snapshot_agent = store.read_agent(&row)?;
    if read_format(&row)?.is_none() {
        // The legacy reader independently checks lineage and reads the
        // authorized prefix. A newer legacy revision does not affect the
        // format decision; indexed reads require an exact captured Agent.
        return Ok(None);
    }
    let advanced = !advance::same_output_head(agent, &snapshot_agent);
    if head_incompatible(
        advanced,
        advance::may_have_advanced(agent, &snapshot_agent, turn),
    ) {
        if capture_head_regressed(
            agent.revision,
            agent.conversation.last_seq,
            snapshot_agent.revision,
            snapshot_agent.conversation.last_seq,
        ) {
            Branch::HeadRegressed.record();
        } else {
            Branch::HeadIncompatible.record();
        }
        advance::check(
            agent,
            &snapshot_agent,
            "indexed",
            "incompatible_or_out_of_bounds",
            false,
            allow_advance,
        )?;
    }
    let captured = store.capture(&snapshot_agent, &mut session).await?;
    let mut reader = Reader {
        message_checkpoint: store.take_message_checkpoint(&mut row),
        store,
        session,
        captured,
        metadata: AgentOutputMetadata {
            agent_id: snapshot_agent.id.clone(),
            through: snapshot_agent.conversation.last_seq,
            created_at: snapshot_agent.created_at.clone(),
            runtime_generation: snapshot_agent.conversation.runtime_generation,
            active_turn: snapshot_agent.conversation.active_turn,
            initial_model: snapshot_agent.profile.content.model.clone(),
            turn: None,
            index: None,
        },
    };
    if let Some(binding) = binding {
        if !bound_turn(
            binding.agent_id.as_str(),
            snapshot_agent.id.as_str(),
            binding.turn_sequence,
            reader.captured.through(),
        ) {
            return Err(SandboxStoreError::CommandOutputMismatch);
        }
        reader.verify_command(binding).await?;
    }
    if let Some(turn) = turn {
        reader.load_turn(turn).await?;
    }
    if advanced {
        let interval = capture_interval(
            agent.conversation.last_seq,
            snapshot_agent.conversation.last_seq,
        )
        .ok_or(SandboxStoreError::SequenceConflict)?;
        let sequences: Vec<_> = (interval.first..=interval.last).collect();
        // Use one snapshot and prove the entire bounded interval before release.
        let mut rows = Vec::with_capacity(sequences.len());
        for page in sequences.chunks(OUTPUT_PAGE_POINTS) {
            rows.extend(reader.source_points(page).await?);
        }
        let index_bytes = reader
            .metadata
            .index
            .as_ref()
            .map(|index| index.totals.text.open_bytes);
        if let Some(expected) = capture_text_read(index_bytes) {
            let published = reader.open_message().await?;
            if !capture_text_matches(expected, published.as_bytes()) {
                return Err(checkpoint_error());
            }
        }
        let proven = history_proves_advance(agent, &snapshot_agent, turn, &rows);
        if !proven {
            Branch::AdvanceUnproved.record();
        }
        advance::check(
            agent,
            &snapshot_agent,
            "indexed",
            if proven { "proved" } else { "unproved" },
            proven,
            allow_advance,
        )?;
    }
    let source = Box::new(reader);
    Ok(Some(AgentResponseCapture {
        source,
        advanced: advanced.then_some(snapshot_agent),
    }))
}

impl<P: ReadPort> Reader<P> {
    // formal: core — Check the exact call and turn after the certified async evidence lookup. | segment_indexed_capture::rules::tool_identity
    async fn captured_tool(
        &mut self,
        call: &str,
    ) -> Result<AgentToolOutputState, SandboxStoreError> {
        let turn = self
            .metadata
            .index
            .as_ref()
            .ok_or_else(corrupt)?
            .turn_sequence;
        let key = format!("{turn}:{}:{call}", call.len());
        let tool = self
            .store
            .tool_evidence(self.captured.active_head(), &key, &mut self.session)
            .await?
            .ok_or_else(corrupt)?;
        if !tool_identity(call, &tool.call_id, turn, tool.turn_sequence) {
            return Err(corrupt());
        }
        Ok(tool)
    }

    // formal: core — Return the published text of the valid checkpoint at the exact captured anchor. | segment_indexed_capture::rules::capture_published_text
    fn published_message(&self) -> Result<String, SandboxStoreError> {
        let checkpoint: AgentMessageCheckpoint = mongodb::bson::deserialize_from_bson(
            self.message_checkpoint
                .clone()
                .ok_or_else(checkpoint_error)?,
        )
        .map_err(|_| checkpoint_error())?;
        match capture_published_text(
            CapturedAnchor {
                through: self.metadata.through,
                active_turn: self.metadata.active_turn,
                generation: self.metadata.runtime_generation,
                conversation: self
                    .metadata
                    .turn
                    .as_ref()
                    .map(|turn| turn.facts.conversation_id.as_str()),
            },
            &checkpoint,
            retained_checkpoint_gate,
            |retained| retained.assembly.published_text(),
        ) {
            Ok(Some(text)) => Ok(text.to_owned()),
            Err(CheckpointRejection::Invalid(error)) => {
                Branch::Checkpoint.record();
                Err(error)
            }
            Ok(None) | Err(CheckpointRejection::AnchorMismatch) => Err(checkpoint_error()),
        }
    }

    // formal: core — Execute the source interval within the captured turn or return its proved refusal. | segment_source_points::rules::point_page
    async fn captured_source_page(
        &mut self,
        after: u64,
        limit: u16,
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        let index = self.metadata.index.as_ref().ok_or_else(corrupt)?;
        let sequences: Vec<_> = match point_page(
            index.turn_sequence,
            index.through_sequence,
            after,
            limit,
            OUTPUT_PAGE_POINTS,
        ) {
            PointPage::Invalid => return Err(SandboxStoreError::InvalidPage),
            PointPage::Exhausted => return Ok(Vec::new()),
            PointPage::Read { first, last } => (first..=last).collect(),
        };
        self.source_points(&sequences).await
    }
}

#[async_trait::async_trait]
impl<P: ReadPort> AgentOutputReader for Reader<P> {
    // formal: no decision — Borrow the captured metadata.
    fn metadata(&self) -> &AgentOutputMetadata {
        &self.metadata
    }
    // formal: blocked — Forward the cursor and limit to the checked change page. | async trait | No choice here. Decided by segment_output_page::rules::output_cursor. | segment_response_reader::the_indexed_reader_port_forwards_each_read_unchanged
    async fn changes(
        &mut self,
        from: u64,
        limit: u16,
    ) -> Result<Vec<AgentOutputChange>, SandboxStoreError> {
        self.output_changes(from, limit).await
    }
    // formal: blocked — Forward the call to the checked tool read. | async trait | No choice here. Decided by segment_indexed_capture::rules::tool_identity. | segment_response_reader::the_indexed_reader_port_forwards_each_read_unchanged
    async fn tool(&mut self, call: &str) -> Result<AgentToolOutputState, SandboxStoreError> {
        self.captured_tool(call).await
    }
    // formal: blocked — Forward the requested sequences to the certified point read. | async trait | No choice here. | segment_response_reader::the_indexed_reader_port_forwards_each_read_unchanged
    async fn points(&mut self, sequences: &[u64]) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        self.source_points(sequences).await
    }
    // formal: blocked — Return the checked published text. | async trait | No choice here. Decided by segment_indexed_capture::rules::capture_published_text. | segment_response_reader::the_indexed_reader_port_forwards_each_read_unchanged
    async fn open_message(&mut self) -> Result<String, SandboxStoreError> {
        self.published_message()
    }
    // formal: blocked — Forward the cursor and limit to the checked source page. | async trait | No choice here. Decided by segment_source_points::rules::point_page. | segment_response_reader::the_indexed_reader_port_forwards_each_read_unchanged
    async fn source_page(
        &mut self,
        after: u64,
        limit: u16,
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        self.captured_source_page(after, limit).await
    }
}

// formal: no decision — Record the checkpoint branch and return the fixed corrupt-index error.
#[track_caller]
fn checkpoint_error() -> SandboxStoreError {
    Branch::Checkpoint.record();
    corrupt()
}

// formal: no decision — Record the index branch and return the fixed corrupt-index error.
#[track_caller]
fn corrupt() -> SandboxStoreError {
    Branch::Index.record();
    SandboxStoreError::Corrupt("indexed Agent output evidence is inconsistent".into())
}
// formal: no decision — Keep the driver error text as storage unavailability.
fn driver(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
