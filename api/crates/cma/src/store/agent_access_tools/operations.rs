use super::*;
use crate::store::agent_tool_open::{self, OpenPublication};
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
        if numbered.is_none()
            && !validation::new_agent(agent)
            && self
                .prior_confirmed_enrollment(&snapshot, agent, session)
                .await?
                .is_none()
        {
            return Ok(None);
        }
        let scope = validation::scope(&snapshot, runtime)?;
        let previous = self.current_record(&scope, session).await?;
        let mut cross_boot_restart = false;
        if let (Some(_), Some(conversation)) = (numbered, request.resume_conversation.as_deref()) {
            let retained = if let Some(r) = previous.as_ref().and_then(|r| r.conversation.as_deref()) {
                Some(r.to_owned())
            } else {
                let Some(prior) = self.prior_confirmed_enrollment(&snapshot, agent, session).await? else {
                    return Ok(None);
                };
                cross_boot_restart = true;
                prior.conversation
            };
            if retained.as_deref() != Some(conversation) {
                return Err(Error::Refused);
            }
        }
        // A retained attachment may read an existing numbered binding. Only the
        // exact pinned dispatch can establish or change numbered authority.
        let retained = previous.as_ref().filter(|record| {
            record.numbered.is_some()
                && record.fence == fence
                && record.binding_request(&request.request_sha256).as_ref() == Some(request)
        });
        let authority_request = match (numbered, retained) {
            (None, Some(record)) => &record.request,
            _ => request,
        };
        let numbered = numbered
            .or_else(|| retained.and_then(|record| record.numbered.as_ref()))
            .cloned();
        let reopened = if let Some(numbered) = numbered.as_ref() {
            self.require_owner_available(&snapshot.resource.lineage.sandbox.owner)
                .await?;
            let confirmed = previous
                .as_ref()
                .and_then(|record| record.conversation.as_deref());
            if self
                .numbered_publication(
                    &snapshot.resource.lineage,
                    authority_request,
                    (fence, numbered, confirmed),
                    session,
                )
                .await?
                .is_none()
            {
                return Err(Error::Refused);
            }
            false
        } else {
            let reopened = self
                .verify_open_in(&snapshot, request, fence, session)
                .await?;
            if reopened
                && previous
                    .as_ref()
                    .is_some_and(|record| record.numbered.is_some())
            {
                return Err(Error::Refused);
            }
            reopened
        };
        let authority = previous.as_ref().map_or(0, |record| record.authority);
        let capability = self.capability_at(&scope, authority)?;
        let transport_origin = previous
            .as_ref()
            .and_then(|record| record.transport_origin.clone());
        let origin = transport_origin
            .as_deref()
            .unwrap_or(self.authority(authority)?.0);
        let canonical_request = authority_request.clone();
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
        if conversation.is_none() {
            if cross_boot_restart || (numbered.is_none() && reopened) {
                let resumed = request.resume_conversation.as_deref().ok_or(Error::Refused)?;
                binding = binding.with_reopened_conversation(resumed).map_err(|_| Error::Refused)?;
            } else if numbered.is_none() {
                if let Some(prepared) = super::super::native_prepared::prepared_conversation_transaction(
                    &self.store, &snapshot, request, session,
                )
                .await?
                {
                    binding = binding.with_prepared_conversation(&prepared).map_err(|_| Error::Refused)?;
                }
            }
        }
        super::super::resource_access::fence_lineage(&self.store, &snapshot.resource, session)
            .await?;
        self.save(
            &OpenRecord {
                authority,
                transport_origin,
                scope,
                request: canonical_request,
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
        let reopened = if let Some(numbered) = record.numbered.as_ref() {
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
            false
        } else {
            self.verify_open_in(&snapshot, &record.request, fence, session)
                .await?
        };
        let binding_request = record
            .binding_request(request_sha256)
            .ok_or(Error::Refused)?;
        let mut expected = HostedAccessToolBinding::new(
            origin,
            capability.clone().into(),
            runtime.clone(),
            &binding_request,
            fence,
            record.conversation.clone(),
        )
        .map_err(|_| Error::Refused)?;
        let mut initial = HostedAccessToolBinding::new(
            origin,
            capability.into(),
            runtime.clone(),
            &binding_request,
            fence,
            None,
        )
        .map_err(|_| Error::Refused)?;
        if record.numbered.is_some()
            && record.request.resume_conversation.as_deref() == Some(conversation)
        {
            initial = initial
                .with_reopened_conversation(conversation)
                .map_err(|_| Error::Refused)?;
            if record.conversation.is_none() {
                expected = expected
                    .with_reopened_conversation(conversation)
                    .map_err(|_| Error::Refused)?;
            }
        } else if record.numbered.is_none() {
            if reopened {
                if record.request.resume_conversation.as_deref() != Some(conversation) {
                    return Err(Error::Refused);
                }
                initial = initial
                    .with_reopened_conversation(conversation)
                    .map_err(|_| Error::Refused)?;
                if record.conversation.is_none() {
                    expected = expected
                        .with_reopened_conversation(conversation)
                        .map_err(|_| Error::Refused)?;
                }
            } else if let Some(prepared) =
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

    async fn prior_confirmed_enrollment(
        &self,
        snapshot: &AgentProvenanceSnapshot,
        agent: &layer2_core::sandbox::Agent,
        session: &mut ClientSession,
    ) -> Result<Option<OpenRecord>> {
        let base = doc! { "agent_id": agent.id.as_str(), "record.conversation": {"$type": "string"} };
        if self.store.agent_access_tools.find_one(base).session(&mut *session).await?.is_none() {
            return Ok(None);
        }
        let creation = record_bson(&snapshot.creation_provenance(&agent.id).map_err(|_| Error::Refused)?)
            .map_err(|_| Error::Unavailable)?;
        let filter = doc! { "agent_id": agent.id.as_str(), "record.conversation": {"$type": "string"}, "record.scope.creation": creation };
        match self.store.agent_access_tools.find_one(filter).session(&mut *session).await? {
            Some(document) => self.records.read(&document).map(Some),
            None => Ok(None),
        }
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
