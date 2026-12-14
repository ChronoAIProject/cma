//! Mongo owner-agent filtering for the Layer 2 read model.

use layer2_core::ids::SubjectId;
use layer2_core::sandbox::store::{
    AgentMessageCheckpoint, AgentReadQueryStore, AgentRetainedOutputCapture, Page, PageRequest,
    SandboxStoreError, MAX_PAGE_SIZE,
};
use layer2_core::sandbox::{
    agent_io::CommandOutputBinding, Agent, AgentListQuery, AgentLogEntry, AgentLogKind,
};
use mongodb::{
    bson::{doc, Document},
    options::ReadConcern,
    ClientSession, Collection,
};

use super::agents::validate_agent_record;
use super::sandbox_mongo::{record_bson, MongoSandboxStore};

#[async_trait::async_trait]
impl AgentReadQueryStore for MongoSandboxStore {
    async fn agent_log_prepared_answer(
        &self,
        agent: &Agent,
        sequence: u64,
    ) -> Result<Option<layer2_core::sandbox::store::AgentLogFinalAnswer>, SandboxStoreError> {
        if !self.legacy_answer_proofs {
            return Ok(None);
        }
        let mut session = super::agent_log_reads::snapshot_session(self).await?;
        super::legacy_answer::read(self, agent, sequence, &mut session).await
    }

    async fn retained_agent_output(
        &self,
        agent: &Agent,
    ) -> Result<Option<layer2_core::sandbox::store::AgentMessageCheckpoint>, SandboxStoreError>
    {
        // The existing sidecar is at most 8 MiB (1 MiB of text). Reading it
        // whole preserves checkpoint validation without a new persisted format.
        let row = self.agents.find_one(doc! {
            "_id": agent.id.as_str(), "record.created_at": &agent.created_at,
            "owner": agent.owner.as_str(), "worktree_id": agent.worktree_id.as_str(),
            "workspace_id": agent.workspace_id.as_str(), "sandbox_id": agent.sandbox_id.as_str(),
        }).projection(doc! {"agent_capacity_prefix_v1": 1}).await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            .ok_or(SandboxStoreError::NotFound)?;
        retained_checkpoint(&row)
    }

    async fn agent_bound_retained_output(
        &self,
        agent: &Agent,
        binding: &CommandOutputBinding,
    ) -> Result<Option<AgentRetainedOutputCapture>, SandboxStoreError> {
        use super::agent_log_reads::integrity::{CapturedIntegrity, LogReadIntegrity};
        use super::agent_log_store::verify_command_at;

        if binding.agent_id != agent.id || binding.turn_sequence > agent.conversation.last_seq {
            return Err(SandboxStoreError::CommandOutputMismatch);
        }
        let mut session = self
            .client
            .start_session()
            .snapshot(true)
            .await
            .map_err(unavailable)?;
        let head = CapturedIntegrity(agent)
            .read_head(self, &agent.id, &mut session)
            .await?
            .ok_or(SandboxStoreError::NotFound)?;
        let start = verify_command_at(self, binding, &head, &mut session).await?;
        let row = self
            .agents
            .find_one(doc! {"_id": agent.id.as_str()})
            .projection(doc! {"agent_capacity_prefix_v1": 1})
            .read_concern(ReadConcern::snapshot())
            .session(&mut session)
            .await
            .map_err(unavailable)?
            .ok_or(SandboxStoreError::NotFound)?;
        let Some(checkpoint) = retained_checkpoint(&row)? else {
            return Ok(None);
        };
        let mut evidence = Vec::new();
        if checkpoint.active_turn == Some(binding.turn_sequence) {
            evidence.push(start);
            let through = agent
                .conversation
                .last_seq
                .min(checkpoint.after_seq.saturating_add(64));
            append_retained_evidence(
                self,
                agent,
                &head,
                checkpoint.after_seq,
                through,
                &mut evidence,
                &mut session,
            )
            .await?;
        }
        Ok(Some(AgentRetainedOutputCapture {
            checkpoint,
            evidence,
        }))
    }

    async fn list_owned_agents(
        &self,
        owner: &SubjectId,
        query: &AgentListQuery,
        page: &PageRequest,
    ) -> Result<Page<Agent>, SandboxStoreError> {
        query_owned_agents(
            &self.agents,
            self.resource_list_batch_reads,
            owner,
            query,
            page,
        )
        .await
    }
}

async fn append_retained_evidence(
    store: &MongoSandboxStore,
    agent: &Agent,
    head: &super::agent_log_reads::integrity::ReadHead,
    after: u64,
    through: u64,
    evidence: &mut Vec<AgentLogEntry>,
    session: &mut ClientSession,
) -> Result<(), SandboxStoreError> {
    let mut remaining: usize = 8 * 1024 * 1024;
    let mut append = |row: AgentLogEntry| -> Result<bool, SandboxStoreError> {
        let size = serde_json::to_vec(&row)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?
            .len();
        remaining = remaining
            .checked_sub(size)
            .ok_or(SandboxStoreError::AgentLogCapacityExceeded)?;
        let boundary = matches!(row.kind, AgentLogKind::StatusChanged { .. });
        evidence.push(row);
        Ok(boundary)
    };
    if after >= through {
        return Ok(());
    }
    if head.segmented.is_some() {
        for sequence in after + 1..=through {
            let row = super::agent_log_store::point_at(store, &agent.id, sequence, head, session)
                .await?
                .ok_or(SandboxStoreError::SequenceConflict)?;
            if append(row)? {
                break;
            }
        }
        return Ok(());
    }
    let mut rows = store
        .agent_log
        .find(doc! {
            "agent_id": agent.id.as_str(),
            "seq": {"$gt": after as i64, "$lte": through as i64},
        })
        .sort(doc! {"seq": 1})
        .limit((through - after) as i64)
        .batch_size(4)
        .read_concern(ReadConcern::snapshot())
        .session(&mut *session)
        .await
        .map_err(unavailable)?;
    for sequence in after + 1..=through {
        let document = rows
            .next(session)
            .await
            .transpose()
            .map_err(unavailable)?
            .ok_or(SandboxStoreError::SequenceConflict)?;
        let row = super::agent_log::read_entry(&document)?;
        head.validate_lineage(&row)?;
        if row.agent_id != agent.id || row.seq != sequence {
            return Err(SandboxStoreError::SequenceConflict);
        }
        if append(row)? {
            break;
        }
    }
    Ok(())
}

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

fn retained_checkpoint(
    row: &Document,
) -> Result<Option<AgentMessageCheckpoint>, SandboxStoreError> {
    row.get("agent_capacity_prefix_v1")
        .map(|value| {
            let prefix: AgentMessageCheckpoint =
                mongodb::bson::deserialize_from_bson(value.clone())
                    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            prefix.validate()?;
            Ok(prefix)
        })
        .transpose()
}

pub(super) fn read_list_agent(bytes: &[u8]) -> Result<Agent, SandboxStoreError> {
    // Decode the nested record once. Keep the envelope for the same identity,
    // lease and query-field checks used by point reads.
    #[derive(serde::Deserialize)]
    struct Row {
        record: Agent,
        #[serde(flatten)]
        fields: Document,
    }

    let row: Row = tracing::debug_span!(target: "cma.agent_inventory", "bson_decode")
        .in_scope(|| mongodb::bson::deserialize_from_slice(bytes))
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    tracing::debug_span!(target: "cma.agent_inventory", "record_decode")
        .in_scope(|| validate_agent_record(&row.fields, row.record))
}

#[tracing::instrument(
    level = "debug",
    target = "cma.agent_inventory",
    name = "selection",
    skip_all
)]
pub(super) async fn query_owned_agents(
    agents: &Collection<Document>,
    batch_reads: bool,
    owner: &SubjectId,
    query: &AgentListQuery,
    page: &PageRequest,
) -> Result<Page<Agent>, SandboxStoreError> {
    if page.limit == 0 || page.limit > MAX_PAGE_SIZE {
        return Err(SandboxStoreError::InvalidPage);
    }
    let mut filter = doc! { "owner": owner.as_str() };
    if let Some(id) = &query.sandbox_id {
        filter.insert("sandbox_id", id.as_str());
    }
    if let Some(id) = &query.workspace_id {
        filter.insert("workspace_id", id.as_str());
    }
    if let Some(status) = query.status {
        let status = record_bson(&status).map_err(SandboxStoreError::Corrupt)?;
        filter.insert("status", status);
    }
    if let Some(cursor) = &page.cursor {
        filter.insert("_id", doc! { "$gt": cursor });
    }

    let mut read = super::mongo_read_telemetry::Read::find(agents.name());
    let mut find = agents
        .find(filter)
        .sort(doc! { "_id": 1 })
        .limit(i64::from(page.limit) + 1);
    if batch_reads {
        find = find.batch_size(u32::from(page.limit) + 2);
    }
    let mut cursor = find
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    let mut items = Vec::with_capacity(usize::from(page.limit) + 1);
    while cursor
        .advance()
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
    {
        let bytes = cursor.current().as_bytes();
        read.document(bytes.len());
        items.push(read_list_agent(bytes)?);
    }
    let has_more = items.len() > usize::from(page.limit);
    if has_more {
        items.pop();
    }
    let next = has_more.then(|| {
        items
            .last()
            .expect("a bounded page has a last item")
            .id
            .to_string()
    });
    read.complete();
    Ok(Page { items, next })
}

#[cfg(test)]
mod tests {
    use layer2_core::sandbox::AgentStatus;
    use mongodb::bson::Bson;

    use super::*;

    #[test]
    fn list_decoder_checks_the_same_agent_and_envelope_as_point_reads() {
        use crate::store::agent_log_segments::{incarnation, mongo_tests::fixtures, FORMAT};
        use crate::store::agents::{agent_document, insert_startup_lease, read_agent};

        let mut agent = fixtures::agent();
        agent.title = Some("List fixture".into());
        let mut row = agent_document(&agent).unwrap();
        let list = |row: &Document| read_list_agent(&row.to_vec().unwrap());
        assert_eq!(list(&row).unwrap(), agent);
        let lease = insert_startup_lease(&agent, &mut row).unwrap();
        assert_eq!(list(&row).unwrap().operation_lease(), Some(&lease));
        assert_eq!(list(&row).unwrap(), read_agent(&row).unwrap());
        row.insert("op_lease", doc! {"op_fence": 17_i64});
        row.insert("document_schema_version", 2_i32);
        row.insert("agent_log_format", FORMAT);
        row.insert("agent_log_incarnation", incarnation(&agent));
        row.insert("agent_log_head_revision", 1_i64);
        let loaded = list(&row).unwrap();
        assert_eq!(loaded, read_agent(&row).unwrap());
        assert_eq!(loaded.operation_fence(), 17);

        for (key, invalid) in [
            ("owner", Bson::String("other".into())),
            ("worktree_id", Bson::String("another".into())),
            ("document_schema_version", Bson::Int64(9)),
            ("agent_log_incarnation", Bson::String("f".repeat(64))),
            ("agent_log_head_revision", Bson::Int32(1)),
            ("record", Bson::Null),
            ("op_lease", Bson::Document(doc! {"op_fence": -1})),
        ] {
            let mut bad = row.clone();
            bad.insert(key, invalid);
            assert!(matches!(
                read_agent(&bad),
                Err(SandboxStoreError::Corrupt(_))
            ));
            assert!(matches!(list(&bad), Err(SandboxStoreError::Corrupt(_))));
        }
        row.remove("record");
        assert!(matches!(list(&row), Err(SandboxStoreError::Corrupt(_))));
    }

    #[test]
    fn status_filter_uses_the_stored_wire_value() {
        assert_eq!(
            record_bson(&AgentStatus::WaitingApproval).unwrap(),
            Bson::String("waiting_approval".into())
        );
    }
}
