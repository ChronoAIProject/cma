use layer2_core::{
    ids::AgentCommandId,
    sandbox::agent_io::{AdmittedAgentCommand, CommandLane, CommandLedgerError},
    AgentId,
};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, SessionCursor,
};

use super::{lane_records, records, ApplyError};
use crate::{CoreStore, AGENTS, AGENT_COMMANDS};

impl CoreStore {
    // formal: blocked — Load a lane and its exact command on the existing session. | MongoDB | Keep the lane when the command is missing.
    pub async fn read_claim_lane_and_command_in_session(
        &self,
        agent: &AgentId,
        command: &AgentCommandId,
        session: &mut ClientSession,
    ) -> Result<Option<(CommandLane, Option<Document>)>, ApplyError> {
        self.read_lane_with(agent, AGENT_COMMANDS, command.as_str(), session)
            .await
    }

    // formal: blocked — Load a lane and its Agent on the existing session. | MongoDB | Keep the lane when the Agent is missing.
    pub async fn read_claim_lane_and_agent_in_session(
        &self,
        agent: &AgentId,
        session: &mut ClientSession,
    ) -> Result<Option<(CommandLane, Option<Document>)>, ApplyError> {
        self.read_lane_with(agent, AGENTS, agent.as_str(), session)
            .await
    }

    // formal: blocked — Read and decode the lane and joined queue on the original session. | MongoDB | Preserve missing-lane, missing-queue and corrupt-row refusals.
    pub async fn read_interrupt_claim_queue_in_session(
        &self,
        agent: &AgentId,
        session: &mut ClientSession,
    ) -> Result<(CommandLane, Vec<(AdmittedAgentCommand, Document)>), ApplyError> {
        let mut rows = self
            .claim_lane_rows(agent, AGENT_COMMANDS, queued_commands(agent), session)
            .await?;
        let mut lane = None;
        let mut ordered = Vec::new();
        while let Some(row) = rows.next(&mut *session).await {
            let mut row = row?;
            if lane.is_none() {
                lane = Some(lane_records::read(&row, agent.as_str())?);
            }
            match row.remove("related") {
                Some(Bson::Document(command)) => ordered.push((records::read(&command)?, command)),
                None => return Err(CommandLedgerError::StaleClaim.into()),
                _ => return Err(CommandLedgerError::Corrupt.into()),
            }
        }
        Ok((lane.ok_or(CommandLedgerError::StaleClaim)?, ordered))
    }

    // formal: blocked — Read and decode the queued command candidates on the original session. | MongoDB | Fail on the first unrecognized row.
    pub async fn read_claim_candidates_in_session(
        &self,
        agent: &AgentId,
        session: &mut ClientSession,
    ) -> Result<Vec<(AdmittedAgentCommand, Document)>, ApplyError> {
        let mut candidates = self
            .command_rows()
            .find(queued_commands(agent))
            .session(&mut *session)
            .await?;
        let mut ordered = Vec::new();
        while let Some(document) = candidates.next(&mut *session).await {
            let document = document?;
            ordered.push((records::read(&document)?, document));
        }
        Ok(ordered)
    }

    // Keep the lane when the related record is missing so orphan handling and
    // lane checks retain their order.
    async fn read_lane_with(
        &self,
        agent: &AgentId,
        collection: &str,
        id: &str,
        session: &mut ClientSession,
    ) -> Result<Option<(CommandLane, Option<Document>)>, ApplyError> {
        let mut rows = self
            .claim_lane_rows(agent, collection, doc! {"_id": id}, session)
            .await?;
        let Some(mut row) = rows.next(&mut *session).await.transpose()? else {
            return Ok(None);
        };
        let lane = lane_records::read(&row, agent.as_str())?;
        let related = match row.remove("related") {
            Some(Bson::Document(row)) => Some(row),
            None => None,
            _ => return Err(CommandLedgerError::Corrupt.into()),
        };
        Ok(Some((lane, related)))
    }

    // Unwind in the lookup so a large queue never becomes one BSON document.
    async fn claim_lane_rows(
        &self,
        agent: &AgentId,
        collection: &str,
        filter: Document,
        session: &mut ClientSession,
    ) -> Result<SessionCursor<Document>, ApplyError> {
        Ok(self
            .command_lanes()
            .aggregate([
                doc! { "$match": { "_id": agent.as_str() } },
                doc! { "$lookup": {
                    "from": collection,
                    "pipeline": [{ "$match": filter }],
                    "as": "related",
                } },
                doc! { "$unwind": { "path": "$related", "preserveNullAndEmptyArrays": true } },
            ])
            .session(&mut *session)
            .await?)
    }
}

fn queued_commands(agent: &AgentId) -> Document {
    doc! { "agent_id": agent.as_str(), "status": { "$in": ["queued", "waiting_action"] } }
}
