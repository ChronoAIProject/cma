use super::*;
use crate::store::{
    agent_control_transaction::restart::plan::{
        PinnedRestartDispatch, PINNED_RESTART_DISPATCH, SETTLED_RESTART_DISPATCH,
    },
    agent_tool_open::{self, OpenIdentity, OpenPublication},
};
use layer2_core::resource_access::ResourceLineage;
use layer2_core::sandbox::store::AgentProvenanceSnapshot;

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
        self.require_owner_available(&snapshot.resource.lineage.sandbox.owner)
            .await?;
        if scope != record.scope {
            return Err(Error::Refused);
        }
        if let Some(numbered) = record.numbered.as_ref() {
            let publication = self
                .numbered_publication(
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
            self.verify_open_in(&snapshot, &record.request, record.fence, session)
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
            {
                return Err(Error::Refused);
            }
        }
        // Discovery returns no Agent identity and cannot admit a grant or a
        // command. The transaction's snapshot proves the current receipt,
        // lineage and runtime without writing to the concurrently publishing
        // Agent. A write fence here starves MCP initialization as first-turn
        // updates advance that same lineage. Actual tool calls and admission
        // retain their mutation fences below and in the consent store.
        Ok(())
    }

    pub(super) async fn resolve_in(
        &self,
        runtime: &RuntimeHandle,
        request: &AgentOpenRequest,
        fence: u64,
        numbered: Option<&NumberedOpen>,
        session: &mut ClientSession,
    ) -> Result<Option<HostedAccessToolBinding>> {
        let snapshot = super::super::agent_provenance::read_snapshot(
            &self.store,
            &AgentId(request.options.slot.0.clone()),
            session,
        )
        .await?;
        // Supplied keys belong to their issuer. CMA cannot revise their scope,
        // and their retained expiry is intentionally unknown. This optional
        // consent tool must not prevent a provider-bound Agent from opening;
        // its required Event Gateway tools have separate binding authority.
        if !snapshot
            .resource
            .lineage
            .sandbox
            .credential
            .source
            .is_managed()
        {
            return Ok(None);
        }
        let agent = snapshot
            .resource
            .lineage
            .agent
            .as_ref()
            .ok_or(Error::Refused)?;
        // A deployment cannot retrofit MCP onto an unproven live conversation.
        // Enrollment survives worker takeover and permits fresh session/load on
        // a replacement runtime, but never grants an Existing bridge a receipt.
        if !validation::new_agent(agent) {
            if self
                .store
                .agent_access_tools
                .find_one(doc! {
                    "agent_id": agent.id.as_str(), "record.conversation": {"$type": "string"},
                })
                .session(&mut *session)
                .await?
                .is_none()
            {
                return Ok(None);
            }
            let previous = self
                .store
                .agent_access_tools
                .find_one(doc! {
                    "agent_id": agent.id.as_str(), "record.conversation": {"$type": "string"},
                    "record.scope.creation": record_bson(&snapshot.creation_provenance(&agent.id)
                        .map_err(|_| Error::Refused)?).map_err(|_| Error::Unavailable)?,
                })
                .session(&mut *session)
                .await?;
            if previous.is_none() {
                return Ok(None);
            }
            self.records
                .read(&previous.expect("existing enrollment was checked"))?;
        }
        let scope = validation::scope(&snapshot, runtime)?;
        let previous = self.current_record(&scope, session).await?;
        // A retained attachment may read an existing numbered binding. Only the
        // exact pinned dispatch can establish or change numbered authority.
        let retained = previous
            .as_ref()
            .filter(|record| record.request == *request && record.fence == fence)
            .and_then(|record| record.numbered.as_ref());
        let numbered = numbered.or(retained).cloned();
        if let Some(numbered) = numbered.as_ref() {
            self.require_owner_available(&snapshot.resource.lineage.sandbox.owner)
                .await?;
            let confirmed = previous
                .as_ref()
                .and_then(|record| record.conversation.as_deref());
            if self
                .numbered_publication(
                    &snapshot.resource.lineage,
                    request,
                    (fence, numbered, confirmed),
                    session,
                )
                .await?
                .is_none()
            {
                return Err(Error::Refused);
            }
        } else {
            self.verify_open_in(&snapshot, request, fence, session)
                .await?;
        }
        let authority = previous.as_ref().map_or(0, |record| record.authority);
        let capability = self.capability_at(&scope, authority)?;
        let transport_origin = previous
            .as_ref()
            .and_then(|record| record.transport_origin.clone());
        let origin = transport_origin
            .as_deref()
            .unwrap_or(self.authority(authority)?.0);
        let conversation = previous.and_then(|record| record.conversation);
        require_conversation(&snapshot, conversation.as_deref(), false)?;
        let mut binding = HostedAccessToolBinding::new(
            origin,
            capability.into(),
            runtime.clone(),
            request,
            fence,
            conversation.clone(),
        )
        .map_err(|_| Error::Refused)?;
        if numbered.is_none() && conversation.is_none() {
            if let Some(prepared) =
                super::super::native_prepared::prepared_conversation_transaction(
                    &self.store,
                    &snapshot,
                    request,
                    session,
                )
                .await?
            {
                binding = binding
                    .with_prepared_conversation(&prepared)
                    .map_err(|_| Error::Refused)?;
            }
        }
        super::super::resource_access::fence_lineage(&self.store, &snapshot.resource, session)
            .await?;
        self.save(
            &OpenRecord {
                authority,
                transport_origin,
                scope,
                request: request.clone(),
                fence,
                numbered,
                conversation,
            },
            session,
        )
        .await?;
        Ok(Some(binding))
    }

    pub(super) async fn confirm_in(
        &self,
        binding: &HostedAccessToolBinding,
        conversation: &str,
        numbered: Option<&NumberedOpen>,
        session: &mut ClientSession,
    ) -> Result<()> {
        let (runtime, slot, request_sha256, fence) = binding.scope();
        let snapshot = super::super::agent_provenance::read_snapshot(
            &self.store,
            &AgentId(slot.0.clone()),
            session,
        )
        .await?;
        let scope = validation::scope(&snapshot, runtime)?;
        let mut record = self
            .current_record(&scope, session)
            .await?
            .ok_or(Error::Refused)?;
        let capability = self.capability_at(&scope, record.authority)?;
        let origin = self.transport_origin(&record)?;
        if numbered.is_some_and(|expected| record.numbered.as_ref() != Some(expected)) {
            return Err(Error::Refused);
        }
        if let Some(numbered) = record.numbered.as_ref() {
            self.require_owner_available(&snapshot.resource.lineage.sandbox.owner)
                .await?;
            if self
                .numbered_publication(
                    &snapshot.resource.lineage,
                    &record.request,
                    (fence, numbered, Some(conversation)),
                    session,
                )
                .await?
                .is_none()
            {
                return Err(Error::Refused);
            }
        } else {
            self.verify_open_in(&snapshot, &record.request, fence, session)
                .await?;
        }
        let mut expected = HostedAccessToolBinding::new(
            origin,
            capability.clone().into(),
            runtime.clone(),
            &record.request,
            fence,
            record.conversation.clone(),
        )
        .map_err(|_| Error::Refused)?;
        let mut initial = HostedAccessToolBinding::new(
            origin,
            capability.into(),
            runtime.clone(),
            &record.request,
            fence,
            None,
        )
        .map_err(|_| Error::Refused)?;
        if record.numbered.is_none() {
            if let Some(prepared) =
                super::super::native_prepared::prepared_conversation_transaction(
                    &self.store,
                    &snapshot,
                    &record.request,
                    session,
                )
                .await?
            {
                if conversation != prepared {
                    return Err(Error::Refused);
                }
                initial = initial
                    .with_prepared_conversation(&prepared)
                    .map_err(|_| Error::Refused)?;
                if record.conversation.is_none() {
                    expected = expected
                        .with_prepared_conversation(&prepared)
                        .map_err(|_| Error::Refused)?;
                }
            }
        }
        // Comparing scope and the exact source-derived binding also excludes a
        // caller-constructed binding carrying another endpoint or capability.
        if record.scope != scope
            || record.fence != fence
            || record.request.request_sha256 != request_sha256
            || (&expected != binding && &initial != binding)
            || record
                .conversation
                .as_deref()
                .is_some_and(|value| value != conversation)
        {
            return Err(Error::Refused);
        }
        require_conversation(&snapshot, Some(conversation), false)?;
        super::super::resource_access::fence_lineage(&self.store, &snapshot.resource, session)
            .await?;
        record.conversation = Some(conversation.into());
        self.save(&record, session).await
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

    pub(in crate::store) fn is_restart_attachment(request: &AgentOpenRequest) -> bool {
        request.resume_conversation.is_some()
            && layer3_adapter::AgentProcessAction::Open
                .incarnation(request.options.slot.as_str(), &request.operation_id)
                != Some(1)
    }

    async fn verify_open_in(
        &self,
        snapshot: &AgentProvenanceSnapshot,
        request: &AgentOpenRequest,
        fence: u64,
        session: &mut ClientSession,
    ) -> Result<()> {
        if !Self::is_restart_attachment(request) {
            return validation::request(snapshot, request, fence);
        }
        Self::restart_attachment_in(
            &self.store,
            session,
            &snapshot.resource.lineage,
            request,
            fence,
        )
        .await?
        .map(|_| ())
        .ok_or(Error::Refused)
    }

    async fn restart_attachment_in(
        store: &MongoSandboxStore,
        session: &mut ClientSession,
        lineage: &ResourceLineage,
        request: &AgentOpenRequest,
        fence: u64,
    ) -> Result<Option<OpenPublication>> {
        let Some(agent) = lineage.agent.as_ref() else {
            return Ok(None);
        };
        let Some(row) = store
            .agents
            .find_one(doc! {"_id": agent.id.as_str()})
            .projection(doc! {PINNED_RESTART_DISPATCH: 1, SETTLED_RESTART_DISPATCH: 1})
            .session(&mut *session)
            .await?
        else {
            return Ok(None);
        };
        for field in [PINNED_RESTART_DISPATCH, SETTLED_RESTART_DISPATCH] {
            let Some(value) = row.get(field) else {
                continue;
            };
            let dispatch: PinnedRestartDispatch =
                mongodb::bson::deserialize_from_bson(value.clone()).map_err(|_| Error::Refused)?;
            if dispatch.attachment != *request || dispatch.write_fence != fence {
                continue;
            }
            return agent_tool_open::read_verified(
                store,
                session,
                lineage,
                &OpenIdentity {
                    effect_id: &dispatch.payload.rt_op_id,
                    request_sha256: &dispatch.payload_sha256,
                    provenance: &dispatch.provenance,
                    conversation_id: request.resume_conversation.as_deref(),
                    write_fence: fence,
                },
            )
            .await
            .map_err(|_| Error::Unavailable);
        }
        Ok(None)
    }
}

fn require_conversation(
    snapshot: &AgentProvenanceSnapshot,
    conversation: Option<&str>,
    published: bool,
) -> Result<()> {
    let agent = snapshot
        .resource
        .lineage
        .agent
        .as_ref()
        .ok_or(Error::Refused)?;
    if conversation.is_some_and(|value| {
        agent
            .conversation
            .conversation_id
            .as_deref()
            .is_some_and(|id| id != value)
            || (published && agent.conversation.conversation_id.as_deref() != Some(value))
    }) {
        return Err(Error::Refused);
    }
    Ok(())
}
