use layer2_core::{
    ids::AgentCommandId,
    sandbox::agent_io::{AdmittedAgentCommand, CommandLane, CommandLedgerError},
    AgentId,
};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, SessionCursor,
};

use super::{
    claim_query_rules::{
        lane_join, optional_record, queue_query, required_record, ClaimRelation, JoinedRecord,
        JoinedRefusal, LaneJoin, QueueQuery, RelatedQuery,
    },
    lane_records, records, ApplyError,
};
use crate::CoreStore;

impl CoreStore {
    // formal: core — Load the original lane and command in the same session. | MongoDB | Use the exact command join; keep the lane when the command is missing. | claim_query_rules::claim_lane_join_rule
    pub async fn read_claim_lane_and_command_in_session(
        &self,
        agent: &AgentId,
        command: &AgentCommandId,
        session: &mut ClientSession,
    ) -> Result<Option<(CommandLane, Option<Document>)>, ApplyError> {
        self.read_lane_with(agent, ClaimRelation::Command(command.as_str()), session)
            .await
    }

    // formal: core — Load the original lane and Agent in the same session. | MongoDB | Use the exact Agent join; keep the lane when the Agent row is missing. | claim_query_rules::claim_lane_join_rule
    pub async fn read_claim_lane_and_agent_in_session(
        &self,
        agent: &AgentId,
        session: &mut ClientSession,
    ) -> Result<Option<(CommandLane, Option<Document>)>, ApplyError> {
        self.read_lane_with(agent, ClaimRelation::Agent, session)
            .await
    }

    // formal: core — Read the retained lane and require each related queue record. | MongoDB | Decode the lane first, then preserve queue cursor order and original driver errors. | claim_query_rules::required_claim_record_rule
    pub async fn read_interrupt_claim_queue_in_session(
        &self,
        agent: &AgentId,
        session: &mut ClientSession,
    ) -> Result<(CommandLane, Vec<(AdmittedAgentCommand, Document)>), ApplyError> {
        let mut rows = self
            .claim_lane_rows(lane_join(agent.as_str(), ClaimRelation::Queue), session)
            .await?;
        let mut lane = None;
        let mut ordered = Vec::new();
        while let Some(row) = rows.next(&mut *session).await {
            let mut row = row?;
            if lane.is_none() {
                lane = Some(lane_records::read(&row, agent.as_str())?);
            }
            let command =
                required_record(observe_related(row.remove("related"))).map_err(joined_refusal)?;
            ordered.push((records::read(&command)?, command));
        }
        Ok((lane.ok_or(CommandLedgerError::StaleClaim)?, ordered))
    }

    // formal: core — Read the exact queue on the original session. | MongoDB | Decode the selected rows in original cursor order. | claim_query_rules::command_queue_filter_rule
    pub async fn read_claim_candidates_in_session(
        &self,
        agent: &AgentId,
        session: &mut ClientSession,
    ) -> Result<Vec<(AdmittedAgentCommand, Document)>, ApplyError> {
        let mut candidates = self
            .command_rows()
            .find(queued_commands(queue_query(agent.as_str())))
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
    // formal: core — Keep the decoded lane when the optional related row is absent. | MongoDB and BSON | Observe the first cursor row, decode its lane, then classify the original related field. | claim_query_rules::optional_claim_record_rule
    async fn read_lane_with(
        &self,
        agent: &AgentId,
        target: ClaimRelation<'_>,
        session: &mut ClientSession,
    ) -> Result<Option<(CommandLane, Option<Document>)>, ApplyError> {
        let mut rows = self
            .claim_lane_rows(lane_join(agent.as_str(), target), session)
            .await?;
        let Some(mut row) = rows.next(&mut *session).await.transpose()? else {
            return Ok(None);
        };
        let lane = lane_records::read(&row, agent.as_str())?;
        let related =
            optional_record(observe_related(row.remove("related"))).map_err(joined_refusal)?;
        Ok(Some((lane, related)))
    }

    // Unwind in the lookup so a large queue never becomes one BSON document.
    // formal: core — Use the original lane and exact related selector on the caller session. | MongoDB | Execute the proved join plan, leaving cursor order to the driver. | claim_query_rules::claim_lane_join_rule
    async fn claim_lane_rows(
        &self,
        plan: LaneJoin<'_>,
        session: &mut ClientSession,
    ) -> Result<SessionCursor<Document>, ApplyError> {
        Ok(self
            .command_lanes()
            .aggregate(encode_lane_join(plan))
            .session(&mut *session)
            .await?)
    }
}

// formal: core — Encode the original left join for one exact lane. | BSON | Apply the planned selector and preserve-empty flag. | claim_query_rules::claim_lane_join_rule
fn encode_lane_join(plan: LaneJoin<'_>) -> [Document; 3] {
    let related = match plan.related {
        RelatedQuery::Id(id) => doc! {plan.id_field: id},
        RelatedQuery::Queued(query) => queued_commands(query),
    };
    [
        doc! { "$match": { plan.id_field: plan.agent } },
        doc! { "$lookup": {
            "from": plan.collection,
            "pipeline": [{ "$match": related }],
            "as": plan.output,
        } },
        doc! { "$unwind": { "path": plan.unwind, "preserveNullAndEmptyArrays": plan.preserve_empty } },
    ]
}

// formal: core — Encode the ordered queue statuses for the original Agent. | BSON | Apply the planned equality and membership predicates. | claim_query_rules::command_queue_filter_rule
fn queued_commands(plan: QueueQuery<'_>) -> Document {
    doc! { plan.agent_field: plan.agent, plan.status_field: { "$in": plan.statuses.to_vec() } }
}

// formal: core — Project the exact BSON shape of a joined record. | BSON | Distinguish absent, document and every other BSON variant. | claim_query_rules::optional_claim_record_rule | claim_query_rules::required_claim_record_rule
fn observe_related(value: Option<Bson>) -> JoinedRecord<Document> {
    match value {
        None => JoinedRecord::Missing,
        Some(Bson::Document(record)) => JoinedRecord::Document(record),
        Some(_) => JoinedRecord::Malformed,
    }
}

// formal: core — Keep the original public refusal for each joined record class. | Error representation | Convert only the two refusal tags chosen by the rule. | claim_query_rules::optional_claim_record_rule | claim_query_rules::required_claim_record_rule
fn joined_refusal(refusal: JoinedRefusal) -> CommandLedgerError {
    match refusal {
        JoinedRefusal::Missing => CommandLedgerError::StaleClaim,
        JoinedRefusal::Malformed => CommandLedgerError::Corrupt,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claim_join_uses_the_original_collections_filters_and_left_join() {
        for (target, collection, expected) in [
            (ClaimRelation::Agent, "agents", doc! {"_id": "agent-1"}),
            (
                ClaimRelation::Command("command-1"),
                "agent_commands",
                doc! {"_id": "command-1"},
            ),
            (
                ClaimRelation::Queue,
                "agent_commands",
                doc! {
                    "agent_id": "agent-1", "status": {"$in": ["queued", "waiting_action"]}
                },
            ),
        ] {
            assert_eq!(
                encode_lane_join(lane_join("agent-1", target)),
                [
                    doc! {"$match": {"_id": "agent-1"}},
                    doc! {"$lookup": {"from": collection, "pipeline": [{"$match": expected}], "as": "related"}},
                    doc! {"$unwind": {"path": "$related", "preserveNullAndEmptyArrays": true}},
                ]
            );
        }
    }
    #[test]
    fn claim_related_record_distinguishes_missing_from_malformed() {
        assert_eq!(
            optional_record(observe_related(None)).map_err(joined_refusal),
            Ok(None)
        );
        assert_eq!(
            required_record(observe_related(None)).map_err(joined_refusal),
            Err(CommandLedgerError::StaleClaim)
        );
        for bad in [Bson::Null, Bson::Int64(1)] {
            assert_eq!(
                optional_record(observe_related(Some(bad.clone()))).map_err(joined_refusal),
                Err(CommandLedgerError::Corrupt)
            );
            assert_eq!(
                required_record(observe_related(Some(bad))).map_err(joined_refusal),
                Err(CommandLedgerError::Corrupt)
            );
        }
        let original = doc! {"_id": "the-command", "status": "queued"};
        assert_eq!(
            required_record(observe_related(Some(Bson::Document(original.clone()))))
                .map_err(joined_refusal),
            Ok(original)
        );
    }
}
