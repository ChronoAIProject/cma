use super::*;
use crate::segment_indexed_turn::{load_turn, TurnRead};
use layer2_core::sandbox::agent_output_index::AgentTurnOutputIndex;

impl<P: ReadPort> Reader<P> {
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

    async fn read_source(
        &mut self,
        points: &[u64],
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        self.source_points(points).await
    }
}
