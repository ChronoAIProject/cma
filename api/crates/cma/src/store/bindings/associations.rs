//! Owner-authorized membership reads over existing Manager records only.
use super::*;
use crate::store::transaction_terminal::GuardedTerminal as _;
use crate::store::{
    agent_provenance,
    outbox_debts::UnbindTarget,
    resource_access::ReadError,
    sandbox_mongo::{TRANSACTION_ATTEMPTS, is_transient, start_transaction},
};
use layer2_core::{
    AgentId, SubjectId,
    resource_access::ResourceAccessStoreError,
    sandbox::{provider_associations::*, store::PageRequest},
};
use mongodb::{ClientSession, options::Hint};
use std::{collections::BTreeMap, time::Duration};

pub(super) const INDEX: &str = "owner_agent_association";
#[cfg(test)]
pub(super) fn index_keys() -> Document {
    doc! {"record.owner": 1, "record.agent_id": 1, "_id": 1}
}
fn query(owner: &SubjectId, id: &AgentId, after: Option<&str>) -> Document {
    let mut query = doc! {"record.owner": owner.as_str(), "record.agent_id": id.as_str()};
    if let Some(after) = after {
        query.insert("_id", doc! {"$gt": after});
    }
    query
}
#[derive(Debug)]
pub(super) enum Error {
    Driver(mongodb::error::Error),
    Domain(SandboxStoreError),
}
impl From<mongodb::error::Error> for Error {
    fn from(error: mongodb::error::Error) -> Self {
        Self::Driver(error)
    }
}
impl From<SandboxStoreError> for Error {
    fn from(error: SandboxStoreError) -> Self {
        Self::Domain(error)
    }
}
impl From<ReadError> for Error {
    fn from(error: ReadError) -> Self {
        match error {
            ReadError::Driver(error) => Self::Driver(error),
            ReadError::Domain(ResourceAccessStoreError::NotFound) => {
                Self::Domain(SandboxStoreError::NotFound)
            }
            ReadError::Domain(ResourceAccessStoreError::Conflict) => {
                Self::Domain(SandboxStoreError::Conflict)
            }
            ReadError::Domain(error) => Self::Domain(SandboxStoreError::Corrupt(error.to_string())),
        }
    }
}
fn unavailable() -> SandboxStoreError {
    SandboxStoreError::Unavailable("provider associations are unavailable".into())
}
#[async_trait::async_trait]
impl AgentProviderAssociationStore for MongoSandboxStore {
    async fn agent_provider_associations(
        &self,
        owner: &SubjectId,
        id: &AgentId,
        page: &PageRequest,
    ) -> Result<AgentProviderAssociationSnapshot, SandboxStoreError> {
        PageRequest::new(page.limit, None)?;
        for _ in 0..TRANSACTION_ATTEMPTS {
            let mut session = self
                .client
                .start_session()
                .await
                .map_err(|_| unavailable())?;
            start_transaction(&mut session)
                .await
                .map_err(|_| unavailable())?;
            let result = read(self, owner, id, page, &mut session).await;
            let _ = session.abort_guarded().await;
            match result {
                Ok(value) => return Ok(value),
                Err(Error::Driver(error)) if is_transient(&error) => continue,
                Err(Error::Domain(error)) => return Err(error),
                Err(Error::Driver(_)) => return Err(unavailable()),
            }
        }
        Err(unavailable())
    }
}
pub(super) async fn read(
    store: &MongoSandboxStore,
    owner: &SubjectId,
    id: &AgentId,
    page: &PageRequest,
    session: &mut ClientSession,
) -> Result<AgentProviderAssociationSnapshot, Error> {
    let provenance = agent_provenance::read_snapshot(store, id, session).await?;
    let creation = provenance.creation_provenance(id)?;
    if &provenance.resource.lineage.sandbox.owner != owner {
        return Err(SandboxStoreError::Conflict.into());
    }
    let after = association_cursor(page, &creation)?;
    let mut cursor = store
        .bindings
        .conversations
        .find(query(owner, id, after.as_deref()))
        .hint(Hint::Name(INDEX.into()))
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
        let mut cursor = store
            .bindings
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
    let snapshot = AgentProviderAssociationSnapshot {
        provenance,
        records,
    };
    association_page(&snapshot, owner, id, page)?;
    Ok(snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn query_is_owner_agent_scoped_before_exclusive_cursor_and_limit() {
        assert_eq!(
            index_keys(),
            doc! {"record.owner": 1, "record.agent_id": 1, "_id": 1}
        );
        assert_eq!(
            query(
                &SubjectId::new("owner"),
                &AgentId("agent".into()),
                Some("last")
            ),
            doc! {"record.owner":"owner", "record.agent_id":"agent", "_id":{"$gt":"last"}}
        );
        assert_eq!(
            query(&SubjectId::new("owner"), &AgentId("agent".into()), None).len(),
            2
        );
    }
}

impl MongoSandboxStore {
    #[cfg(test)]
    pub(crate) async fn seed_agent_delete_binding(
        &self,
        binding: &ProviderBinding,
        conversation: &BindingConversation,
    ) -> Result<(), SandboxStoreError> {
        self.bindings
            .records
            .insert_one(binding_document(binding)?)
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        self.bindings
            .conversations
            .insert_one(conversation_document(conversation)?)
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        Ok(())
    }

    /// Seal the current bindings owned by the Sandbox.
    pub(in crate::store) async fn retire_sandbox_route_bindings(
        &self,
        tx: &mut ClientSession,
        sandbox_id: &layer2_core::SandboxId,
        owner: &SubjectId,
    ) -> Result<Vec<String>, mongodb::error::Error> {
        self.retire_route_bindings(tx, sandbox_id, owner, None)
            .await
    }

    pub(in crate::store) async fn retire_agent_route_bindings(
        &self,
        tx: &mut ClientSession,
        agent: &layer2_core::sandbox::Agent,
    ) -> Result<Vec<String>, mongodb::error::Error> {
        use layer2_core::sandbox::binding::BindingConversationState;

        let mut rows = self
            .bindings
            .conversations
            .find(doc! {
                "record.owner": agent.owner.as_str(),
                "record.agent_id": agent.id.as_str(),
                "record.sandbox_id": agent.sandbox_id.as_str(),
                "record.workspace_id": agent.workspace_id.as_str(),
                "record.worktree_id": agent.worktree_id.as_str(),
                "record.state": {"$nin": ["retiring", "retired"]},
            })
            .session(&mut *tx)
            .await?;
        let mut conversations = Vec::new();
        while rows.advance(&mut *tx).await? {
            conversations.push(
                read_conversation(rows.deserialize_current()?)
                    .map_err(mongodb::error::Error::custom)?,
            );
        }
        let now = layer2_core::now_rfc3339();
        for mut conversation in conversations {
            let previous_revision =
                integer(conversation.revision).map_err(mongodb::error::Error::custom)?;
            conversation.revision = conversation.revision.checked_add(1).ok_or_else(|| {
                mongodb::error::Error::custom("binding conversation revision exhausted")
            })?;
            conversation.state = BindingConversationState::Retiring;
            conversation.updated_at = now
                .as_str()
                .max(conversation.updated_at.as_str())
                .to_owned();
            let mut fields =
                conversation_document(&conversation).map_err(mongodb::error::Error::custom)?;
            let id = fields
                .remove("_id")
                .expect("conversation document carries its identity");
            fields.remove("document_schema_version");
            let result = self
                .bindings
                .conversations
                .update_one(
                    doc! {
                        "_id": id,
                        "revision": previous_revision,
                        "record.agent_id": agent.id.as_str(),
                        "record.owner": agent.owner.as_str(),
                    },
                    doc! {"$set": fields},
                )
                .session(&mut *tx)
                .await?;
            if result.matched_count != 1 {
                return Err(mongodb::error::Error::custom(SandboxStoreError::Conflict));
            }
        }
        // Shared bindings keep their other conversations and gateway connection.
        self.retire_route_bindings(tx, &agent.sandbox_id, &agent.owner, Some(agent))
            .await
    }

    async fn retire_route_bindings(
        &self,
        tx: &mut ClientSession,
        sandbox_id: &layer2_core::SandboxId,
        owner: &SubjectId,
        agent: Option<&layer2_core::sandbox::Agent>,
    ) -> Result<Vec<String>, mongodb::error::Error> {
        use layer2_core::sandbox::binding::{BindingState, BindingWork};

        let mut filter = doc! {
            "record.sandbox_id": sandbox_id.as_str(),
            "record.owner": owner.as_str(),
            "record.state.status": {"$ne": "retired"},
        };
        if let Some(agent) = agent {
            filter.insert("record.workspace_id", agent.workspace_id.as_str());
            filter.insert("record.existing_agent.agent_id", agent.id.as_str());
            filter.insert(
                "record.existing_agent.worktree_id",
                agent.worktree_id.as_str(),
            );
        }
        let mut cursor = self
            .bindings
            .records
            .find(filter)
            .sort(doc! {"_id": 1})
            .session(&mut *tx)
            .await?;
        let mut bindings = Vec::new();
        while cursor.advance(&mut *tx).await? {
            bindings.push(
                read_binding(cursor.deserialize_current()?)
                    .map_err(mongodb::error::Error::custom)?,
            );
        }
        let mut disabled = Vec::with_capacity(bindings.len());
        let now = layer2_core::now_rfc3339();
        for current in bindings {
            if &current.owner != owner
                || &current.sandbox_id != sandbox_id
                || current.state == BindingState::Retired
                || agent.is_some_and(|agent| {
                    current.workspace_id != agent.workspace_id
                        || current.existing_agent.as_ref().is_none_or(|target| {
                            target.agent_id != agent.id || target.worktree_id != agent.worktree_id
                        })
                })
            {
                return Err(mongodb::error::Error::custom(SandboxStoreError::Conflict));
            }
            let mut next = current.clone();
            next.state = BindingState::Retired;
            next.work = if next.previous.is_some() {
                BindingWork::RetirePreviousConversations
            } else {
                BindingWork::RetireCurrentConversations
            };
            next.advance_revision(now.as_str().max(current.updated_at.as_str()).to_owned())
                .map_err(mongodb::error::Error::custom)?;
            validate_binding_write(Some(&current), Some(current.revision), &next)
                .map_err(mongodb::error::Error::custom)?;
            let mut fields = binding_document(&next).map_err(mongodb::error::Error::custom)?;
            fields.remove("_id");
            fields.remove("document_schema_version");
            let result = self.bindings.records.update_one(doc! {
                "_id": &current.binding_id,
                "revision": integer(current.revision).map_err(mongodb::error::Error::custom)?,
                "generation": integer(current.generation).map_err(mongodb::error::Error::custom)?,
                "record.sandbox_id": sandbox_id.as_str(),
                "record.owner": owner.as_str(),
            }, doc! {"$set": fields}).session(&mut *tx).await?;
            if result.matched_count != 1 {
                return Err(mongodb::error::Error::custom(SandboxStoreError::Conflict));
            }
            disabled.push(current.binding_id);
        }
        Ok(disabled)
    }
}

impl MongoSandboxStore {
    pub(in crate::store) async fn capture_owned_channel_routes(
        &self,
        tx: &mut ClientSession,
        bindings: &[String],
        owner: &SubjectId,
    ) -> Result<Vec<UnbindTarget>, mongodb::error::Error> {
        let bots: Collection<Document> = self
            .client
            .database(&self.agents.namespace().db)
            .collection("bots");
        let mut rows = bots
            .find(doc! {
                "owner": owner.as_str(),
                "deleted": false,
                "bot.resources.channel.binding_id": {"$in": bindings.to_vec()},
                "bot.request.connection_ref": {"$type": "string"},
            })
            .session(&mut *tx)
            .await?;
        let mut targets = std::collections::BTreeSet::new();
        let mut captured = Vec::new();
        while rows.advance(&mut *tx).await? {
            let row = rows.deserialize_current()?;
            let target = route_target(&row, bindings, owner)?;
            let id = row
                .get_str("_id")
                .map_err(mongodb::error::Error::custom)?
                .to_owned();
            let revision = row
                .get_i64("revision")
                .map_err(mongodb::error::Error::custom)?;
            captured.push((id, revision, target));
        }
        for (id, revision, target) in captured {
            // Take a write conflict with a concurrent Bot route replacement so
            // the outbox only receives the channel version sealed by this commit.
            let matched = bots
                .update_one(
                    doc! {
                        "_id": id,
                        "owner": owner.as_str(),
                        "revision": revision,
                        "bot.resources.channel.binding_id": &target.binding_id,
                    },
                    doc! {"$inc": {"route_retirement_sequence": 1i64}},
                )
                .session(&mut *tx)
                .await?
                .matched_count;
            if matched != 1 {
                return Err(mongodb::error::Error::custom(
                    "stored channel changed during retirement",
                ));
            }
            targets.insert(target);
        }
        Ok(targets.into_iter().collect())
    }
}

fn route_target(
    row: &Document,
    bindings: &[String],
    owner: &SubjectId,
) -> Result<UnbindTarget, mongodb::error::Error> {
    let invalid =
        || mongodb::error::Error::custom("stored channel does not match its owned binding");
    let bot = row.get_document("bot").map_err(|_| invalid())?;
    let request = bot.get_document("request").map_err(|_| invalid())?;
    let channel = bot
        .get_document("resources")
        .and_then(|resources| resources.get_document("channel"))
        .map_err(|_| invalid())?;
    let connection_ref = request.get_str("connection_ref").map_err(|_| invalid())?;
    let channel_id = channel.get_str("channel_id").map_err(|_| invalid())?;
    let binding_id = channel.get_str("binding_id").map_err(|_| invalid())?;
    let version = channel
        .get_i64("version")
        .ok()
        .and_then(|value| u64::try_from(value).ok())
        .filter(|version| *version > 0)
        .ok_or_else(invalid)?;
    if row
        .get_str("_id")
        .ok()
        .zip(bot.get_str("bot_id").ok())
        .is_none_or(|(id, bot_id)| id != bot_id)
        || row.get_str("owner").ok() != Some(owner.as_str())
        || bot.get_str("owner").ok() != Some(owner.as_str())
        || row.get_bool("deleted").ok() != Some(false)
        || bot.get_str("state").ok() == Some("deleted")
        || row
            .get_i64("revision")
            .ok()
            .zip(bot.get_i64("revision").ok())
            .is_none_or(|(revision, bot_revision)| revision <= 0 || revision != bot_revision)
        || !bindings.iter().any(|binding| binding == binding_id)
        || channel_id.is_empty()
        || connection_ref.is_empty()
    {
        return Err(invalid());
    }
    Ok(UnbindTarget {
        channel_id: channel_id.into(),
        connection_ref: connection_ref.into(),
        binding_id: binding_id.into(),
        version,
    })
}

#[cfg(test)]
mod route_tests {
    use super::*;

    #[test]
    fn capture_channel_uses_the_sealed_binding_owner_and_version() {
        let owner = SubjectId::new("test-owner");
        let bindings = ["binding-a".to_string()];
        let mut row = doc! {
            "_id": "bot-a", "owner": owner.as_str(), "revision": 2i64, "deleted": false,
            "bot": {
                "bot_id": "bot-a", "owner": owner.as_str(), "revision": 2i64, "state": "active",
                "request": {"connection_ref": "shared-test-connection"},
                "resources": {"channel": {"channel_id": "channel-a", "binding_id": "binding-a", "version": 8i64}},
            },
        };
        let target = route_target(&row, &bindings, &owner).unwrap();
        assert_eq!(target.channel_id, "channel-a");
        assert_eq!(target.connection_ref, "shared-test-connection");
        assert_eq!(target.binding_id, "binding-a");
        assert_eq!(target.version, 8);
        assert!(route_target(&row, &["sibling-binding".into()], &owner).is_err());
        assert!(route_target(&row, &bindings, &SubjectId::new("other-owner")).is_err());
        row.insert("revision", 3i64);
        assert!(route_target(&row, &bindings, &owner).is_err());
    }
}
