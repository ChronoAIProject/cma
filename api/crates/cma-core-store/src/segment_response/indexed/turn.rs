use super::*;

impl<P: ReadPort> Reader<P> {
    pub(super) async fn load_turn(&mut self, turn: u64) -> Result<(), SandboxStoreError> {
        if turn == 0 || turn > self.captured.through() {
            return Err(SandboxStoreError::NotFound);
        }
        let head = self.captured.active_head();
        let facts = self
            .store
            .turn_evidence(head, &turn.to_string(), &mut self.session)
            .await?
            .ok_or_else(corrupt)?;
        let index = self
            .store
            .turn_output_evidence(head, &turn.to_string(), &mut self.session)
            .await?
            .ok_or_else(corrupt)?;
        if index.agent_id != self.metadata.agent_id
            || index.turn_sequence != turn
            || facts.turn_sequence != turn
            || index.through_sequence > self.captured.through()
            || facts
                .end_sequence
                .is_some_and(|s| s > index.through_sequence)
        {
            return Err(corrupt());
        }
        index.validate().map_err(|_| corrupt())?;
        facts
            .validate(index.through_sequence)
            .map_err(|_| corrupt())?;
        let mut sequences = vec![turn];
        if index.through_sequence < self.captured.through() {
            sequences.push(index.through_sequence + 1);
        }
        let rows = self.source_points(&sequences).await?;
        if !matches!(&rows[0].kind, AgentLogKind::TurnStarted { turn_sequence, origin_key, model }
            if *turn_sequence == turn && origin_key == &facts.origin_key && model == &facts.model)
            || rows[0].appended_at != facts.started_at
            || rows.get(1).is_some_and(|row| !matches!(&row.kind, AgentLogKind::TurnStarted {turn_sequence, ..} if *turn_sequence == row.seq))
        { return Err(corrupt()); }
        self.metadata.turn = Some(facts::convert(*facts)?);
        self.metadata.index = Some(index);
        Ok(())
    }
}
