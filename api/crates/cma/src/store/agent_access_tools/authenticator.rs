use super::operations::require_conversation;
use super::*;
use crate::store::agent_tool_open::{self, OpenPublication};
use layer2_core::sandbox::agent_access::AgentAccessError;
use layer2_core::sandbox::agent_access_tool::AgentAccessToolAuthenticator;

impl MongoAgentAccessToolSource {
    pub(super) async fn setup_in(
        &self,
        capability: &str,
        session: &mut ClientSession,
    ) -> Result<()> {
        let document = self
            .store
            .agent_access_tools
            .find_one(doc! {"_id": records::hash(capability)})
            .session(&mut *session)
            .await?
            .ok_or(Error::Refused)?;
        let record = self.records.read(&document)?;
        let snapshot = super::super::agent_provenance::read_snapshot(
            &self.store,
            &record.scope.creation.agent_id,
            session,
        )
        .await?;
        let scope = validation::scope(
            &snapshot,
            &RuntimeHandle(record.scope.runtime.runtime_id.clone()),
        )?;
        if scope != record.scope {
            self.require_owner_available(&snapshot.resource.lineage.sandbox.owner)
                .await?;
            return Err(Error::Refused);
        }
        let (owner_available, publication) = tokio::join!(
            self.require_owner_available(&snapshot.resource.lineage.sandbox.owner),
            async {
                if let Some(numbered) = record.numbered.as_ref() {
                    let publication = self
                        .numbered_setup_publication(
                            &snapshot.resource.lineage,
                            &record.request,
                            (record.fence, numbered, record.conversation.as_deref()),
                            session,
                        )
                        .await?;
                    if publication.is_none() {
                        return Err(Error::Refused);
                    }
                } else if record.conversation.is_none() {
                    self.verify_open_in(&snapshot, &record.request, record.fence, None, session)
                        .await?;
                } else {
                    require_conversation(&snapshot, record.conversation.as_deref(), false)?;
                    if Self::is_restart_attachment(&record.request)
                        && Self::restart_attachment_in(
                            &self.store,
                            session,
                            &snapshot.resource.lineage,
                            &record.request,
                            record.fence,
                        )
                        .await?
                        .is_none()
                        && !self
                            .reopened_attachment_in(
                                &snapshot.resource.lineage,
                                &record.request,
                                record.fence,
                                session,
                            )
                            .await?
                    {
                        return Err(Error::Refused);
                    }
                }
                Ok(())
            },
        );
        owner_available?;
        publication?;
        // Discovery returns no Agent identity and cannot admit a grant or a
        // command. The transaction's snapshot proves the current receipt,
        // lineage and runtime without writing to the concurrently publishing
        // Agent. A write fence here starves MCP initialization as first-turn
        // updates advance that same lineage. Actual tool calls and admission
        // retain their mutation fences below and in the consent store.
        Ok(())
    }

    pub(super) async fn authenticate_in(
        &self,
        capability: &str,
        session: &mut ClientSession,
    ) -> Result<AuthenticatedAgentAccess> {
        let document = self
            .store
            .agent_access_tools
            .find_one(doc! {"_id": records::hash(capability)})
            .session(&mut *session)
            .await?
            .ok_or(Error::Refused)?;
        let record = self.records.read(&document)?;
        let snapshot = super::super::agent_provenance::read_snapshot(
            &self.store,
            &record.scope.creation.agent_id,
            session,
        )
        .await?;
        let scope = validation::scope(
            &snapshot,
            &RuntimeHandle(record.scope.runtime.runtime_id.clone()),
        )?;
        self.require_owner_available(&snapshot.resource.lineage.sandbox.owner)
            .await?;
        if record.scope != scope {
            return Err(Error::Refused);
        }
        let conversation = record.conversation.ok_or(Error::Refused)?;
        require_conversation(&snapshot, Some(&conversation), true)?;
        let lineage = &snapshot.resource.lineage;
        let published = if let Some(numbered) = record.numbered.as_ref() {
            self.numbered_publication(
                lineage,
                &record.request,
                (record.fence, numbered, Some(&conversation)),
                session,
            )
            .await?
                == Some(OpenPublication::Published)
        } else if Self::is_restart_attachment(&record.request) {
            Self::restart_attachment_in(
                &self.store,
                session,
                lineage,
                &record.request,
                record.fence,
            )
            .await?
                == Some(OpenPublication::Published)
                || self
                    .reopened_attachment_in(lineage, &record.request, record.fence, session)
                    .await?
        } else {
            agent_tool_open::published(lineage, &record.request)
        };
        if !published {
            return Err(Error::Refused);
        }
        super::super::resource_access::fence_lineage(&self.store, &snapshot.resource, session)
            .await?;
        Ok(AuthenticatedAgentAccess {
            agent_id: scope.creation.agent_id.clone(),
            owner: snapshot.resource.lineage.sandbox.owner.clone(),
            sandbox_id: scope.creation.sandbox_id.clone(),
            conversation,
            runtime: scope.runtime,
            creation: scope.creation,
        })
    }
}

#[async_trait::async_trait]
impl AgentAccessToolAuthenticator for MongoAgentAccessToolSource {
    async fn authenticate_setup(
        &self,
        capability: &str,
    ) -> std::result::Result<(), AgentAccessError> {
        MongoAgentAccessToolSource::authenticate_setup(self, capability)
            .await
            .map_err(map)
    }

    async fn authenticate(
        &self,
        capability: &str,
    ) -> std::result::Result<AuthenticatedAgentAccess, AgentAccessError> {
        MongoAgentAccessToolSource::authenticate(self, capability)
            .await
            .map_err(map)
    }
}

fn map(error: AdapterError) -> AgentAccessError {
    match error {
        AdapterError::AccessRevoked => AgentAccessError::AccountDeletionInProgress,
        AdapterError::Unavailable(_) | AdapterError::TransactionCleanupCapacityExhausted => {
            AgentAccessError::Unavailable
        }
        _ => AgentAccessError::Forbidden,
    }
}

#[test]
fn account_deletion_is_a_typed_authentication_refusal() {
    assert_eq!(
        map(AdapterError::AccessRevoked.context("current owner authority")),
        AgentAccessError::AccountDeletionInProgress,
    );
    assert_eq!(
        map(AdapterError::Rejected(
            "account_deletion_in_progress".into()
        )),
        AgentAccessError::Forbidden,
        "diagnostic text does not establish the refusal category",
    );
}
