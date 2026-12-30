use super::*;
use cma_core_store::segment_indexed_turn::{load_turn, TurnRead};
use layer2_core::sandbox::{agent_output_index::AgentTurnOutputIndex, AgentLogTurnFacts};

impl Reader<'_> {
    pub(super) async fn load_turn(&mut self, turn: u64) -> Result<(), SandboxStoreError> {
        let agent_id = self.metadata.agent_id.clone();
        let through = self.captured.through();
        let (facts, index) = load_turn(self, &agent_id, through, turn, corrupt).await?;
        self.metadata.turn = Some(facts);
        self.metadata.index = Some(index);
        Ok(())
    }
}

impl TurnRead for Reader<'_> {
    async fn read_facts(&mut self, turn: u64) -> Result<Box<AgentLogTurnFacts>, SandboxStoreError> {
        let record = projection::evidence(
            self.store,
            self.captured.active_head(),
            "turn",
            &turn.to_string(),
            &mut self.session,
        )
        .await
        .map_err(transaction)?
        .ok_or_else(corrupt)?;
        let projection::EvidenceRecord::Turn { facts } = record else {
            return Err(corrupt());
        };
        Ok(facts)
    }

    async fn read_index(&mut self, turn: u64) -> Result<AgentTurnOutputIndex, SandboxStoreError> {
        let output = projection::evidence(
            self.store,
            self.captured.active_head(),
            "turn_output",
            &turn.to_string(),
            &mut self.session,
        )
        .await
        .map_err(transaction)?
        .ok_or_else(corrupt)?;
        let projection::EvidenceRecord::TurnOutput { index } = output else {
            return Err(corrupt());
        };
        Ok(index)
    }

    async fn read_source(
        &mut self,
        points: &[u64],
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        self.source_points(points).await
    }
}
