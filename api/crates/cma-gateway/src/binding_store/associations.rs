//! Indexed owner and Agent scope for Gateway associations and provider tools.
use super::{BindingFenceStore, FenceError};
use crate::rules::binding_fence_rules::{
    association_parent, association_scan_limit, association_scope, tool_agent_identity,
    tool_generation_scope, AssociationAccess, AssociationScope, ToolAgentIdentity,
    ToolAgentIdentityFields,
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

// formal: blocked — Encode the Agent association page. | mongodb::bson::doc! | rules::binding_fence_rules::association_scope proves the exact owner, Agent and optional cursor. | binding_documents::gateway_association_and_tool_filters_preserve_scope_and_borrowed_policy
pub fn association_page_filter(
    owner: &SubjectId,
    agent: &AgentId,
    after: Option<&str>,
) -> Document {
    association_filter(association_scope(
        owner.as_str(),
        agent.as_str(),
        AssociationAccess::Page(after),
    ))
}

// formal: blocked — Encode the owner-scoped provider-tool filter. | mongodb::bson::doc! | rules::binding_fence_rules::association_scope proves the exact owner and Agent and excludes borrowed rows. | binding_documents::gateway_association_and_tool_filters_preserve_scope_and_borrowed_policy
pub fn tool_owner_agent_filter(owner: &str, agent: &str) -> Document {
    association_filter(association_scope(owner, agent, AssociationAccess::Tool))
}

// formal: blocked — Encode the generation-scoped tool filter. | mongodb::bson::doc! | rules::binding_fence_rules::tool_generation_scope proves the exact binding, Agent and signed revision or its range refusal. | binding_documents::gateway_association_and_tool_filters_preserve_scope_and_borrowed_policy
pub fn tool_generation_agent_filter(
    binding: &str,
    generation: u64,
    agent: &str,
) -> Result<Document, SandboxStoreError> {
    let (binding, generation, agent) = tool_generation_scope(binding, generation, agent)
        .ok_or_else(|| {
            SandboxStoreError::Corrupt("binding version exceeds the BSON integer range".into())
        })?;
    Ok(doc! {
        "binding_id": binding,
        "generation": generation,
        "record.agent_id": agent,
        "record.borrowed": {"$ne": true},
    })
}

// formal: blocked — Encode the prepared scope and its optional selectors. | mongodb::bson::doc! | rules::binding_fence_rules::association_scope proves the exact owner, Agent, cursor and borrowed-row filter. | binding_documents::gateway_association_and_tool_filters_preserve_scope_and_borrowed_policy
fn association_filter(scope: AssociationScope<'_>) -> Document {
    let mut filter = doc! {"record.owner": scope.owner, "record.agent_id": scope.agent};
    if let Some(after) = scope.after {
        filter.insert("_id", doc! {"$gt": after});
    }
    if scope.exclude_borrowed {
        filter.insert("record.borrowed", doc! {"$ne": true});
    }
    filter
}

/// Retained owner and Agent scope for an indexed association page.
pub struct BindingAssociationPage<'a> {
    pub owner: &'a SubjectId,
    pub agent: &'a AgentId,
    pub after: Option<&'a str>,
    pub limit: u16,
}

impl BindingFenceStore<'_> {
    // formal: blocked — Join the retained rows in order under one snapshot. | MongoDB Cursor and ClientSession, BSON and BTreeMap | rules::binding_fence_rules::{association_scope, association_scan_limit, association_parent} prove the page scope, exact lookahead and required parent. | binding_documents::gateway_association_and_tool_filters_preserve_scope_and_borrowed_policy
    pub async fn association_records(
        &self,
        page: BindingAssociationPage<'_>,
        session: &mut ClientSession,
        read_binding: fn(Document) -> Result<ProviderBinding, SandboxStoreError>,
        read_conversation: fn(Document) -> Result<BindingConversation, SandboxStoreError>,
    ) -> Result<Vec<ProviderAssociationRecord>, FenceError> {
        let lookahead = association_scan_limit(page.limit);
        let mut cursor = self
            .conversations
            .find(association_page_filter(page.owner, page.agent, page.after))
            .hint(Hint::Name(OWNER_AGENT_ASSOCIATION_INDEX.into()))
            .sort(doc! {"_id": 1})
            .limit(i64::from(lookahead))
            .max_time(Duration::from_secs(10))
            .session(&mut *session)
            .await?;
        let mut conversations = Vec::with_capacity(lookahead as usize);
        while cursor.advance(&mut *session).await? {
            conversations.push(read_conversation(cursor.deserialize_current()?)?);
        }
        let mut parents = BTreeMap::new();
        if !conversations.is_empty() {
            let ids: Vec<String> = conversations.iter().map(|c| c.binding_id.clone()).collect();
            let mut cursor = self
                .records
                .find(doc! {"_id": {"$in": ids}})
                .limit(i64::from(lookahead))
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
                let binding = association_parent(parents.get(&conversation.binding_id).cloned())
                    .map_err(|reason| SandboxStoreError::Corrupt(reason.into()))?;
                Ok(ProviderAssociationRecord {
                    conversation,
                    binding,
                })
            })
            .collect::<Result<Vec<_>, SandboxStoreError>>()?;
        Ok(records)
    }
}
