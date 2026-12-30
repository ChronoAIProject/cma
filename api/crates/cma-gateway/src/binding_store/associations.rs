//! Indexed owner and Agent scope for Gateway associations and provider tools.
use super::{BindingFenceStore, FenceError};
use crate::binding_documents::integer;
use crate::rules::binding_fence_rules::{
    tool_agent_identity, ToolAgentIdentity, ToolAgentIdentityFields,
};
use layer2_core::{
    sandbox::{
        binding::{BindingConversation, ProviderBinding},
        provider_associations::ProviderAssociationRecord,
        store::SandboxStoreError,
    },
    AgentId, SubjectId,
};
use mongodb::{
    bson::{doc, Document},
    options::Hint,
    ClientSession,
};
use std::{collections::BTreeMap, time::Duration};

pub const OWNER_AGENT_ASSOCIATION_INDEX: &str = "owner_agent_association";

// formal: no decision — Build the fixed MongoDB projection for Agent identity evidence.
pub fn tool_agent_identity_projection() -> Document {
    doc! {
        "document_schema_version": 1,
        "owner": 1,
        "sandbox_id": 1,
        "creation_key": 1,
        "record.owner": 1,
        "record.sandbox_id": 1,
        "record.creation_key": 1,
    }
}

/// Read the exact provider-tool Agent identity from the projected BSON record.
// formal: core — Supply typed BSON field pairs and the requested Agent ID to the identity rule. | rules::binding_fence_rules::tool_agent_identity
pub fn read_tool_agent_identity<'a>(
    document: &'a Document,
    agent_id: &'a str,
) -> Option<ToolAgentIdentity<'a>> {
    let record = document.get_document("record").ok()?;
    tool_agent_identity(
        agent_id,
        ToolAgentIdentityFields {
            agent_id: document.get_str("_id").ok(),
            owner: (document.get_str("owner").ok(), record.get_str("owner").ok()),
            sandbox_id: (
                document.get_str("sandbox_id").ok(),
                record.get_str("sandbox_id").ok(),
            ),
            creation_key: (
                document.get_str("creation_key").ok(),
                record.get_str("creation_key").ok(),
            ),
        },
    )
}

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

/// Retained owner and Agent scope for an indexed association page.
pub struct BindingAssociationPage<'a> {
    pub owner: &'a SubjectId,
    pub agent: &'a AgentId,
    pub after: Option<&'a str>,
    pub limit: u16,
}

impl BindingFenceStore<'_> {
    // Proof open — Prove the bounded indexed scan and exact parent join inside the caller's snapshot session.
    pub async fn association_records(
        &self,
        page: BindingAssociationPage<'_>,
        session: &mut ClientSession,
        read_binding: fn(Document) -> Result<ProviderBinding, SandboxStoreError>,
        read_conversation: fn(Document) -> Result<BindingConversation, SandboxStoreError>,
    ) -> Result<Vec<ProviderAssociationRecord>, FenceError> {
        let mut cursor = self
            .conversations
            .find(association_page_filter(page.owner, page.agent, page.after))
            .hint(Hint::Name(OWNER_AGENT_ASSOCIATION_INDEX.into()))
            .sort(doc! {"_id": 1})
            .limit(i64::from(page.limit) + 1)
            .max_time(Duration::from_secs(10))
            .session(&mut *session)
            .await?;
        let mut conversations = Vec::with_capacity(usize::from(page.limit) + 1);
        while cursor.advance(&mut *session).await? {
            conversations.push(read_conversation(cursor.deserialize_current()?)?);
        }
        let mut parents = BTreeMap::new();
        if !conversations.is_empty() {
            let ids: Vec<String> = conversations.iter().map(|c| c.binding_id.clone()).collect();
            let mut cursor = self
                .records
                .find(doc! {"_id": {"$in": ids}})
                .limit(i64::from(page.limit) + 1)
                .max_time(Duration::from_secs(10))
                .session(&mut *session)
                .await?;
            while cursor.advance(&mut *session).await? {
                let binding = read_binding(cursor.deserialize_current()?)?;
                parents.insert(binding.binding_id.clone(), binding);
            }
        }
        let records = conversations
            .into_iter()
            .map(|conversation| {
                let binding = parents
                    .get(&conversation.binding_id)
                    .cloned()
                    .ok_or_else(|| {
                        SandboxStoreError::Corrupt("provider association parent is missing".into())
                    })?;
                Ok(ProviderAssociationRecord {
                    conversation,
                    binding,
                })
            })
            .collect::<Result<Vec<_>, SandboxStoreError>>()?;
        Ok(records)
    }
}
