use super::*;
pub(super) use cma_core_store::agent_log_segments::transcript_materialize::append;
use cma_core_store::agent_log_segments::transcript_materialize::TranscriptHeaderRequest;

pub(super) async fn header(
    store: &MongoSandboxStore,
    source: &capture::CapturedLog,
    session: &mut ClientSession,
    facts: &AgentLogTurnFacts,
    watermark: u64,
) -> Result<AgentTranscriptTurn, SandboxStoreError> {
    let header = TranscriptHeaderRequest::new(facts, source.through())?;
    let rows = points(store, source, session, header.source_points()).await?;
    header.materialize(&rows, watermark)
}
