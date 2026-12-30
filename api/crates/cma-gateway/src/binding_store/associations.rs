//! Indexed owner and Agent scope for Gateway associations and provider tools.
use crate::binding_documents::integer;
use layer2_core::{sandbox::store::SandboxStoreError, AgentId, SubjectId};
use mongodb::bson::{doc, Document};

// Proof open — Bind the original owner and Agent IDs and the exclusive cursor to their exact BSON fields.
pub fn association_page_filter(
    owner: &SubjectId,
    agent: &AgentId,
    after: Option<&str>,
) -> Document {
    let mut filter = owner_agent_filter(owner.as_str(), agent.as_str());
    if let Some(after) = after {
        filter.insert("_id", doc! {"$gt": after});
    }
    filter
}

// Proof open — Bind exact owner and Agent scope and the exclusion of borrowed rows.
pub fn tool_owner_agent_filter(owner: &str, agent: &str) -> Document {
    let mut filter = owner_agent_filter(owner, agent);
    filter.insert("record.borrowed", doc! {"$ne": true});
    filter
}

// Proof open — Bind exact generation and Agent scope and the exclusion of borrowed rows.
pub fn tool_generation_agent_filter(
    binding: &str,
    generation: u64,
    agent: &str,
) -> Result<Document, SandboxStoreError> {
    Ok(doc! {
        "binding_id": binding,
        "generation": integer(generation)?,
        "record.agent_id": agent,
        "record.borrowed": {"$ne": true},
    })
}

// Proof open — Bind exact owner and Agent IDs to the two indexed fields.
fn owner_agent_filter(owner: &str, agent: &str) -> Document {
    doc! {"record.owner": owner, "record.agent_id": agent}
}
