//! Shared query machinery selects full records or a bounded lineage projection.
use layer2_core::sandbox::{store::SandboxStoreError, SandboxAgentLineage};
use mongodb::bson::{doc, Document};

pub mod rules;
use rules::{projection_revision_matches, projection_text_matches};

pub trait AgentReader {
    type Record;
    fn projection() -> Option<Document>;
    fn read(document: &Document) -> Result<Self::Record, SandboxStoreError>;
    fn id(record: &Self::Record) -> &str;
}

pub struct Projected;
impl AgentReader for Projected {
    type Record = SandboxAgentLineage;
    // formal: no decision — Return the existing literal indexed and aggregate query projection.
    fn projection() -> Option<Document> {
        // Both copies are needed: a corrupt indexed query field must still be
        // rejected against the authoritative aggregate's lineage field.
        Some(doc! {
            "_id":1, "document_schema_version":1,
            "agent_log_format":1, "agent_log_incarnation":1, "agent_log_head_revision":1,
            "creation_key":1, "record.creation_key":1, "record.created_at":1,
            "owner":1, "sandbox_id":1, "workspace_id":1, "worktree_id":1, "revision":1,
            "record.id":1, "record.owner":1, "record.sandbox_id":1,
            "record.workspace_id":1, "record.worktree_id":1, "record.revision":1,
        })
    }
    // formal: core — Qualify the projected identity, signed revision and segmented incarnation. | BSON deserializer and digest | Read the envelope before projecting the exact indexed and aggregate fields, then compare the segmented incarnation only when present. Also decided by snapshot_agent_projection::rules::projection_revision_matches, rules::retained_text. | snapshot_agent_projection::rules::projection_text_matches
    fn read(document: &Document) -> Result<SandboxAgentLineage, SandboxStoreError> {
        use crate::{
            agent_log_segments::{incarnation_fields, read_format},
            rules::retained_text,
        };
        // Agent envelopes support both retained and segmented schemas. Keep
        // their existing discriminator and identity checks without reading logs.
        let format = read_format(document)?;
        let mut record = document
            .get_document("record")
            .map_err(|_| invalid())?
            .clone();
        let Some(mongodb::bson::Bson::String(creation_key)) = record.remove("creation_key") else {
            return Err(invalid());
        };
        let Some(mongodb::bson::Bson::String(created_at)) = record.remove("created_at") else {
            return Err(invalid());
        };
        let agent: SandboxAgentLineage =
            mongodb::bson::deserialize_from_document(record).map_err(|_| invalid())?;
        if !projection_revision_matches(agent.revision, document.get_i64("revision").ok())
            || !projection_text_matches(
                [
                    agent.id.as_str(),
                    agent.owner.as_str(),
                    agent.sandbox_id.as_str(),
                    agent.workspace_id.as_str(),
                    agent.worktree_id.as_str(),
                    &creation_key,
                ],
                [
                    document.get_str("_id").ok(),
                    document.get_str("owner").ok(),
                    document.get_str("sandbox_id").ok(),
                    document.get_str("workspace_id").ok(),
                    document.get_str("worktree_id").ok(),
                    document.get_str("creation_key").ok(),
                ],
            )
            || format.is_some_and(|(identity, _)| {
                retained_text(
                    Some(identity),
                    &incarnation_fields(agent.id.as_str(), &creation_key, &created_at),
                )
                .is_err()
            })
        {
            return Err(invalid());
        }
        Ok(agent)
    }
    // formal: no decision — Borrow the already decoded Agent identifier.
    fn id(record: &SandboxAgentLineage) -> &str {
        record.id.as_str()
    }
}

// formal: no decision — Render the existing projection corruption error.
fn invalid() -> SandboxStoreError {
    SandboxStoreError::Corrupt("Agent lineage projection disagrees with its aggregate".into())
}
