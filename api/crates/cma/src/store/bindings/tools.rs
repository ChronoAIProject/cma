//! Durable provider tool-open authority; no dependency on legacy bridge records.
use super::*;
use crate::store::sandbox_mongo::{read_record, record_bson};
use layer3_adapter::hosted::{
    HostedProviderToolBinding, HostedProviderToolSource, HostedToolOpenReceipt,
};
use layer3_adapter::{AdapterError, AgentOpenRequest, RuntimeHandle};
use mongodb::ClientSession;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[cfg(test)]
mod binding_evidence_tests;
#[cfg(test)]
mod index_tests;
mod relay;
mod relay_auth;
#[cfg(test)]
mod relay_tests;
mod relay_transport;
#[cfg(test)]
mod schema_tests;
#[cfg(test)]
mod tests;
mod transaction;
#[cfg(test)]
mod transaction_tests;
mod validation;
use transaction::{Operation, Outcome};
use validation::Scope;

pub(crate) struct MongoProviderToolSource {
    standing: Arc<dyn layer2_core::account_deletion::AccountStanding>,
    store: Arc<MongoSandboxStore>,
    relay: Option<relay::Authority>,
}

impl MongoProviderToolSource {
    pub(crate) fn new(store: Arc<MongoSandboxStore>) -> Arc<Self> {
        Arc::new(Self {
            store,
            relay: None,
            standing: Arc::new(layer2_core::account_deletion::AvailableAccounts),
        })
    }
    pub(crate) fn with_account_standing(
        mut self: Arc<Self>,
        standing: Arc<dyn layer2_core::account_deletion::AccountStanding>,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("relay standing configured before sharing")
            .standing = standing;
        self
    }

    async fn resolve_in(
        &self,
        runtime: &RuntimeHandle,
        request: &AgentOpenRequest,
        fence: u64,
        session: &mut ClientSession,
    ) -> transaction::Result<Option<(HostedProviderToolBinding, Scope)>> {
        // Resolve the Agent owner via _id first so binding_conversations uses
        // the existing owner_agent_association index instead of a COLLSCAN.
        let agent_row = self
            .store
            .agents
            .find_one(doc! {"_id": &request.options.slot.0})
            .projection(agent_identity_projection())
            .session(&mut *session)
            .await?
            .ok_or_else(refused)?;
        let agent = agent_identity(&agent_row, &request.options.slot.0)?;
        let document = match self
            .store
            .bindings
            .conversations
            .find_one(owner_agent_conversation_query(agent.owner, agent.agent_id))
            .session(&mut *session)
            .await?
        {
            Some(document) => document,
            None => {
                let Some(document) = self
                    .resolve_unmatched_managed_binding(agent, session)
                    .await?
                else {
                    return Ok(None);
                };
                document
            }
        };
        self.store
            .bindings
            .safety
            .require_associations()
            .map_err(unavailable)?;
        let conversation = read_conversation(document).map_err(unavailable)?;
        let binding = self
            .store
            .bindings
            .records
            .find_one(doc! {"_id": &conversation.binding_id})
            .session(&mut *session)
            .await?
            .map(read_binding)
            .transpose()
            .map_err(unavailable)?
            .ok_or_else(refused)?;
        if binding.tool_endpoint.is_none() {
            return Ok(None);
        }
        let snapshot = crate::store::agent_provenance::read_snapshot(
            &self.store,
            &conversation.agent_id,
            session,
        )
        .await?;
        let (scope, proxy) =
            validation::validate(&snapshot, &binding, &conversation, runtime, request, fence)?;
        let id = scope.id()?;
        let previous = self
            .store
            .bindings
            .tool_opens
            .find_one(doc! {"_id": &id})
            .session(&mut *session)
            .await?;
        let receipt = previous
            .as_ref()
            .map(|document| read(document, &scope))
            .transpose()?;
        // A binding write or conversation retirement conflicts with this fence.
        // Lineage fencing similarly excludes a stopped/replaced Agent or parent.
        let guarded = self.store.bindings.records.update_one(
            doc! {"_id": &binding.binding_id, "revision": integer(binding.revision).map_err(unavailable)?,
                "document_schema_version": DOCUMENT_SCHEMA_VERSION},
            doc! {"$inc": {"tool_open_fence": 1_i64}},
        ).session(&mut *session).await?;
        if guarded.matched_count != 1 {
            return Err(refused().into());
        }
        crate::store::resource_access::fence_lineage(&self.store, &snapshot.resource, session)
            .await?;
        let attachment = HostedProviderToolBinding::new(
            id,
            runtime.clone(),
            request.clone(),
            fence,
            proxy,
            receipt.as_ref().map(|record| HostedToolOpenReceipt {
                boot_id: record.boot_id.clone(),
                conversation: record.conversation.clone(),
            }),
        )?;
        let attachment = self
            .relay_for_open(
                attachment,
                &scope,
                receipt.is_some()
                    || request.resume_conversation.is_some()
                    || snapshot
                        .resource
                        .lineage
                        .agent
                        .as_ref()
                        .is_some_and(|agent| agent.conversation.conversation_id.is_some()),
                session,
            )
            .await?;
        Ok(Some((attachment, scope)))
    }
}

#[async_trait::async_trait]
impl HostedProviderToolSource for MongoProviderToolSource {
    async fn resolve(
        &self,
        runtime: &RuntimeHandle,
        request: &AgentOpenRequest,
        authority_fence: u64,
    ) -> layer3_adapter::Result<Option<HostedProviderToolBinding>> {
        match self
            .run(Operation::Resolve(runtime, request, authority_fence))
            .await?
        {
            Outcome::Resolved(binding) => Ok(binding.map(|binding| *binding)),
            _ => unreachable!("resolve returns a binding"),
        }
    }

    async fn confirm_open(
        &self,
        attachment: &HostedProviderToolBinding,
        conversation: &str,
    ) -> layer3_adapter::Result<()> {
        if conversation.is_empty()
            || conversation.len() > 512
            || conversation.trim() != conversation
            || conversation.chars().any(char::is_control)
        {
            return Err(refused());
        }
        self.run(Operation::Confirm(attachment, conversation))
            .await?;
        Ok(())
    }

    async fn prepare_transport(
        &self,
        binding: &HostedProviderToolBinding,
        origin: &str,
        conversation: &str,
        sequence: u64,
    ) -> layer3_adapter::Result<HostedProviderToolBinding> {
        match self
            .run(Operation::Transport(
                binding,
                Some(origin),
                conversation,
                sequence,
            ))
            .await?
        {
            Outcome::Resolved(Some(binding)) => Ok(*binding),
            _ => unreachable!("transport preparation returns a binding"),
        }
    }

    async fn confirm_transport(
        &self,
        binding: &HostedProviderToolBinding,
        conversation: &str,
        sequence: u64,
    ) -> layer3_adapter::Result<()> {
        self.run(Operation::Transport(binding, None, conversation, sequence))
            .await?;
        Ok(())
    }
}

impl MongoProviderToolSource {
    async fn confirm_in(
        &self,
        attachment: &HostedProviderToolBinding,
        conversation: &str,
        session: &mut ClientSession,
    ) -> transaction::Result<()> {
        let (runtime, request, fence, proxy) = attachment.scope();
        let observed = attachment.observed().ok_or_else(refused)?;
        observed.validate_for(proxy).map_err(AdapterError::from)?;
        let (current, scope) = self
            .resolve_in(runtime, request, fence, session)
            .await?
            .ok_or_else(refused)?;
        if current.scope() != attachment.scope()
            || !current.same_transport(attachment)
            || current.provenance_sha256() != attachment.provenance_sha256()
            || scope
                .runtime
                .boot_id
                .as_ref()
                .is_some_and(|boot| boot != &observed.boot_id)
        {
            return Err(refused().into());
        }
        // The durable Agent conversation, if already installed, must agree too.
        let snapshot =
            crate::store::agent_provenance::read_snapshot(&self.store, &scope.agent_id, session)
                .await?;
        if snapshot
            .resource
            .lineage
            .agent
            .as_ref()
            .ok_or_else(refused)?
            .conversation
            .conversation_id
            .as_deref()
            .is_some_and(|id| id != conversation)
        {
            return Err(refused().into());
        }
        let id = scope.id()?;
        let previous = self
            .store
            .bindings
            .tool_opens
            .find_one(doc! {"_id": &id})
            .session(&mut *session)
            .await?;
        if previous
            .as_ref()
            .map(|document| read(document, &scope))
            .transpose()?
            .is_some_and(|receipt| receipt.conversation != conversation)
        {
            return Err(refused().into());
        }
        self.confirm_relay_open(attachment, &scope, conversation, session)
            .await?;
        let record = OpenRecord {
            scope,
            boot_id: observed.boot_id.clone(),
            conversation: conversation.into(),
        };
        let document = doc! {"_id": &id, "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "record": record_bson(&record).map_err(unavailable)?};
        self.store
            .bindings
            .tool_opens
            .replace_one(doc! {"_id": id}, document)
            .upsert(true)
            .session(&mut *session)
            .await?;
        Ok(())
    }
    /// On an indexed owner+agent miss, check durable Sandbox binding evidence so
    /// a managed binding Agent with a mismatched or missing conversation refuses
    /// instead of silently opening without its required provider tool.
    async fn resolve_unmatched_managed_binding(
        &self,
        agent: AgentIdentity<'_>,
        session: &mut ClientSession,
    ) -> transaction::Result<Option<Document>> {
        let sandbox_row = self
            .store
            .sandboxes
            .find_one(doc! {"_id": agent.sandbox_id})
            .session(&mut *session)
            .await?
            .ok_or_else(refused)?;
        let sandbox = crate::store::sandboxes::read_sandbox(&sandbox_row).map_err(unavailable)?;
        if sandbox.owner.as_str() != agent.owner {
            return Err(refused().into());
        }
        let layer2_core::sandbox::SandboxCredentialSource::Binding {
            binding_id,
            tool_endpoint,
        } = &sandbox.credential.source
        else {
            return Ok(None);
        };
        let binding = self
            .store
            .bindings
            .records
            .find_one(doc! {"_id": binding_id})
            .session(&mut *session)
            .await?
            .map(read_binding)
            .transpose()
            .map_err(unavailable)?
            .ok_or_else(refused)?;
        if let Some(document) = self
            .store
            .bindings
            .conversations
            .find_one(binding_generation_agent_query(
                &binding.binding_id,
                binding.generation,
                agent.agent_id,
            )?)
            .session(&mut *session)
            .await?
        {
            return Ok(Some(document));
        }
        if agent.creation_key.starts_with("binding:")
            && (tool_endpoint.is_some() || binding.tool_endpoint.is_some())
        {
            return Err(refused().into());
        }
        Ok(None)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AgentIdentity<'a> {
    agent_id: &'a str,
    owner: &'a str,
    sandbox_id: &'a str,
    creation_key: &'a str,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct OpenRecord {
    scope: Scope,
    boot_id: String,
    conversation: String,
}

fn read(document: &Document, scope: &Scope) -> layer3_adapter::Result<OpenRecord> {
    let record: OpenRecord = read_record(document).map_err(unavailable)?;
    if document.get_str("_id").ok() != Some(scope.id()?.as_str()) || &record.scope != scope {
        return Err(refused());
    }
    Ok(record)
}

fn agent_identity_projection() -> Document {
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

fn agent_identity<'a>(
    document: &'a Document,
    agent_id: &'a str,
) -> layer3_adapter::Result<AgentIdentity<'a>> {
    crate::store::agent_log_segments::require_agent_version(document).map_err(unavailable)?;
    if document.get_str("_id").ok() != Some(agent_id) {
        return Err(unavailable(()));
    }
    let record = document.get_document("record").map_err(unavailable)?;
    let owner = matching_non_empty(document, record, "owner")?;
    let sandbox_id = matching_non_empty(document, record, "sandbox_id")?;
    let creation_key = matching_non_empty(document, record, "creation_key")?;
    Ok(AgentIdentity {
        agent_id,
        owner,
        sandbox_id,
        creation_key,
    })
}

fn matching_non_empty<'a>(
    document: &'a Document,
    record: &'a Document,
    field: &str,
) -> layer3_adapter::Result<&'a str> {
    let outer = document.get_str(field).map_err(unavailable)?;
    let inner = record.get_str(field).map_err(unavailable)?;
    if outer.is_empty() || outer != inner {
        return Err(unavailable(()));
    }
    Ok(outer)
}

fn owner_agent_conversation_query(owner: &str, agent_id: &str) -> Document {
    doc! {
        "record.owner": owner,
        "record.agent_id": agent_id,
        "record.borrowed": {"$ne": true},
    }
}

fn binding_generation_agent_query(
    binding_id: &str,
    generation: u64,
    agent_id: &str,
) -> layer3_adapter::Result<Document> {
    Ok(doc! {
        "binding_id": binding_id,
        "generation": integer(generation).map_err(unavailable)?,
        "record.agent_id": agent_id,
        "record.borrowed": {"$ne": true},
    })
}

fn refused() -> AdapterError {
    AdapterError::Rejected("provider tool creation or runtime authority does not match".into())
}

fn unavailable<T>(_: T) -> AdapterError {
    AdapterError::Unavailable("provider tool authority storage is unavailable".into())
}
