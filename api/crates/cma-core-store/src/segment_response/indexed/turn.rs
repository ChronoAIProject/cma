use super::*;
use crate::segment_indexed_turn::{load_turn, TurnRead};
use layer2_core::sandbox::agent_output_index::AgentTurnOutputIndex;

impl<P: ReadPort> Reader<P> {
    // formal: core — Retain the turn facts and index only after their proved lineage and source checks. | segment_indexed_turn::rules::turn_index_matches
    pub(super) async fn load_turn(&mut self, turn: u64) -> Result<(), SandboxStoreError> {
        let agent_id = self.metadata.agent_id.clone();
        let through = self.captured.through();
        let (facts, index) = load_turn(self, &agent_id, through, turn, corrupt).await?;
        self.metadata.turn = Some(facts);
        self.metadata.index = Some(index);
        Ok(())
    }
}

impl<P: ReadPort> TurnRead for Reader<P> {
    // formal: no decision — Look up the requested turn under the captured head. A missing record has only the fixed corrupt refusal.
    async fn read_facts(&mut self, turn: u64) -> Result<Box<AgentLogTurnFacts>, SandboxStoreError> {
        self.store
            .turn_evidence(
                self.captured.active_head(),
                &turn.to_string(),
                &mut self.session,
            )
            .await?
            .ok_or_else(corrupt)
    }

    // formal: no decision — Look up the requested turn index under the captured head. A missing record has only the fixed corrupt refusal.
    async fn read_index(&mut self, turn: u64) -> Result<AgentTurnOutputIndex, SandboxStoreError> {
        self.store
            .turn_output_evidence(
                self.captured.active_head(),
                &turn.to_string(),
                &mut self.session,
            )
            .await?
            .ok_or_else(corrupt)
    }

    // formal: no decision — Forward the planned points to the certified point read.
    async fn read_source(
        &mut self,
        points: &[u64],
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        self.source_points(points).await
    }
}
