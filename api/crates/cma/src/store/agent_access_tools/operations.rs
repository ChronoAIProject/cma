use super::*;
use layer2_core::sandbox::store::AgentProvenanceSnapshot;

impl MongoAgentAccessToolSource {
    pub(super) async fn resolve_in(
        &self,
        runtime: &RuntimeHandle,
        request: &AgentOpenRequest,
        fence: u64,
        numbered: Option<&NumberedOpen>,
        session: &mut ClientSession,
    ) -> Result<(
        Option<HostedAccessToolBinding>,
        Option<records::WrittenReceipt>,
    )> {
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
            return Ok((None, None));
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
            return Ok((None, None));
        }
        let scope = validation::open_scope(&snapshot, runtime, numbered.map(|_| fence))?;
        self.store
            .verify_agent_owner_in_session(&scope.creation.agent_id, session)
            .await?;
        let previous = self.current_record(&scope, session).await?;
        let mut cross_boot_restart = false;
        if let (Some(_), Some(conversation)) = (numbered, request.resume_conversation.as_deref()) {
            let retained =
                if let Some(r) = previous.as_ref().and_then(|r| r.conversation.as_deref()) {
                    Some(r.to_owned())
                } else {
                    let Some(prior) = self
                        .prior_confirmed_enrollment(&snapshot, agent, session)
                        .await?
                    else {
                        return Ok((None, None));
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
                .verify_open_in(&snapshot, request, fence, previous.as_ref(), session)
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
        let conversation = previous
            .as_ref()
            .and_then(|record| record.conversation.clone());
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
                let resumed = request
                    .resume_conversation
                    .as_deref()
                    .ok_or(Error::Refused)?;
                binding = binding
                    .with_reopened_conversation(resumed)
                    .map_err(|_| Error::Refused)?;
            } else if numbered.is_none() {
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
        }
        super::super::resource_access::fence_lineage(&self.store, &snapshot.resource, session)
            .await?;
        let record = OpenRecord {
            authority,
            transport_origin,
            scope,
            request: canonical_request,
            fence,
            numbered,
            conversation,
        };
        let receipt = self
            .save_receipt(record, previous.as_ref(), session)
            .await?;
        Ok((Some(binding), Some(receipt)))
    }

    pub(super) async fn confirm_in(
        &self,
        binding: &HostedAccessToolBinding,
        conversation: &str,
        numbered: Option<&NumberedOpen>,
        session: &mut ClientSession,
    ) -> Result<records::WrittenReceipt> {
        let (runtime, slot, request_sha256, fence) = binding.scope();
        let snapshot = super::super::agent_provenance::read_snapshot(
            &self.store,
            &AgentId(slot.0.clone()),
            session,
        )
        .await?;
        let scope = validation::scope(&snapshot, runtime)?;
        self.store
            .verify_agent_owner_in_session(&scope.creation.agent_id, session)
            .await?;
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
            self.verify_open_in(&snapshot, &record.request, fence, Some(&record), session)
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
        let previous = record.clone();
        super::super::resource_access::fence_lineage(&self.store, &snapshot.resource, session)
            .await?;
        record.conversation = Some(conversation.into());
        self.save_receipt(record, Some(&previous), session).await
    }

    async fn prior_confirmed_enrollment(
        &self,
        snapshot: &AgentProvenanceSnapshot,
        agent: &layer2_core::sandbox::Agent,
        session: &mut ClientSession,
    ) -> Result<Option<OpenRecord>> {
        let base =
            doc! { "agent_id": agent.id.as_str(), "record.conversation": {"$type": "string"} };
        if self
            .store
            .agent_access_tools
            .find_one(base)
            .session(&mut *session)
            .await?
            .is_none()
        {
            return Ok(None);
        }
        let creation = record_bson(
            &snapshot
                .creation_provenance(&agent.id)
                .map_err(|_| Error::Refused)?,
        )
        .map_err(|_| Error::Unavailable)?;
        let filter = doc! { "agent_id": agent.id.as_str(), "record.conversation": {"$type": "string"}, "record.scope.creation": creation };
        match self
            .store
            .agent_access_tools
            .find_one(filter)
            .session(&mut *session)
            .await?
        {
            Some(document) => self.records.read(&document).map(Some),
            None => Ok(None),
        }
    }
}

pub(super) fn require_conversation(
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
