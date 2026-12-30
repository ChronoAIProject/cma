//! One captured snapshot per bounded output observation; never a history fold.
use super::*;
use layer2_core::dependency_diagnostics::response_integrity::Branch;
use layer2_core::sandbox::{
    agent_output_index::{AgentOutputChange, AgentToolOutputState},
    store::indexed::{
        AgentOutputMetadata, AgentOutputReader, OUTPUT_PAGE_CHANGES, OUTPUT_PAGE_POINTS,
    },
    AgentLogEntry,
};
use mongodb::{
    bson::{doc, Bson},
    options::ReadConcern,
    ClientSession,
};

mod facts;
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
    if advanced && !advance::may_have_advanced(agent, &snapshot_agent, turn) {
        if snapshot_agent.revision < agent.revision
            || snapshot_agent.conversation.last_seq < agent.conversation.last_seq
        {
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
        if binding.agent_id != snapshot_agent.id
            || binding.turn_sequence > reader.captured.through()
        {
            return Err(SandboxStoreError::CommandOutputMismatch);
        }
        reader.verify_command(binding).await?;
    }
    if let Some(turn) = turn {
        reader.load_turn(turn).await?;
    }
    if advanced {
        let sequences: Vec<_> =
            (agent.conversation.last_seq + 1..=snapshot_agent.conversation.last_seq).collect();
        // Use one snapshot and prove the entire bounded interval before release.
        let mut rows = Vec::with_capacity(sequences.len());
        for page in sequences.chunks(OUTPUT_PAGE_POINTS) {
            rows.extend(reader.source_points(page).await?);
        }
        if let Some(open_bytes) = reader
            .metadata
            .index
            .as_ref()
            .map(|index| &index.totals.text)
            .filter(|text| text.is_open())
            .map(|text| text.open_bytes as usize)
        {
            if reader.open_message().await?.len() != open_bytes {
                return Err(checkpoint_error());
            }
        }
        let proven = advance::classify(agent, &snapshot_agent, turn, &rows)
            == SandboxStoreError::CaptureAdvanced;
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
    Ok(Some(AgentResponseCapture {
        source: Box::new(reader),
        advanced: advanced.then_some(snapshot_agent),
    }))
}

#[async_trait::async_trait]
impl<P: ReadPort> AgentOutputReader for Reader<P> {
    fn metadata(&self) -> &AgentOutputMetadata {
        &self.metadata
    }
    async fn changes(
        &mut self,
        from: u64,
        limit: u16,
    ) -> Result<Vec<AgentOutputChange>, SandboxStoreError> {
        self.output_changes(from, limit).await
    }
    async fn tool(&mut self, call: &str) -> Result<AgentToolOutputState, SandboxStoreError> {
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
        if tool.call_id != call || tool.turn_sequence != turn {
            return Err(corrupt());
        }
        Ok(tool)
    }
    async fn points(&mut self, sequences: &[u64]) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        self.source_points(sequences).await
    }
    async fn open_message(&mut self) -> Result<String, SandboxStoreError> {
        let checkpoint: layer2_core::sandbox::store::AgentMessageCheckpoint =
            mongodb::bson::deserialize_from_bson(
                self.message_checkpoint
                    .clone()
                    .ok_or_else(checkpoint_error)?,
            )
            .map_err(|_| checkpoint_error())?;
        checkpoint
            .validate()
            .inspect_err(|_| Branch::Checkpoint.record())?;
        if checkpoint.after_seq != self.metadata.through
            || checkpoint.active_turn != self.metadata.active_turn
            || Some(checkpoint.runtime_generation) != self.metadata.runtime_generation
            || self
                .metadata
                .turn
                .as_ref()
                .is_none_or(|turn| turn.facts.conversation_id != checkpoint.native_conversation_id)
        {
            return Err(checkpoint_error());
        }
        checkpoint
            .assembly
            .published_text()
            .map(str::to_owned)
            .ok_or_else(checkpoint_error)
    }
    async fn source_page(
        &mut self,
        after: u64,
        limit: u16,
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        let index = self.metadata.index.as_ref().ok_or_else(corrupt)?;
        if limit == 0
            || usize::from(limit) > OUTPUT_PAGE_POINTS
            || after < index.turn_sequence.saturating_sub(1)
            || after > index.through_sequence
        {
            return Err(SandboxStoreError::InvalidPage);
        }
        let end = index
            .through_sequence
            .min(after.saturating_add(u64::from(limit)));
        if end == after {
            return Ok(vec![]);
        }
        let sequences: Vec<_> = (after + 1..=end).collect();
        self.source_points(&sequences).await
    }
}

#[track_caller]
fn checkpoint_error() -> SandboxStoreError {
    Branch::Checkpoint.record();
    corrupt()
}

#[track_caller]
fn corrupt() -> SandboxStoreError {
    Branch::Index.record();
    SandboxStoreError::Corrupt("indexed Agent output evidence is inconsistent".into())
}
fn driver(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
