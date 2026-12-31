use crate::sandbox::AgentCreationProvenanceExt;
use super::*;
use crate::sandbox::store::{AgentProvenanceSnapshot, AgentProvenanceStore};

#[async_trait::async_trait]
impl AgentProvenanceStore for InMemorySandboxStore {
    async fn agent_provenance_snapshot(
        &self,
        id: &AgentId,
    ) -> Result<AgentProvenanceSnapshot, SandboxStoreError> {
        let state = self.lock();
        snapshot(&state, id)
    }
}

pub(super) fn snapshot(
    state: &State,
    id: &AgentId,
) -> Result<AgentProvenanceSnapshot, SandboxStoreError> {
    let resource = super::resource_access::snapshot(
        state,
        &crate::resource_access::ResourceTarget::Agent {
            agent_id: id.clone(),
        },
    )
    .map_err(|error| match error {
        crate::resource_access::ResourceAccessStoreError::NotFound => SandboxStoreError::NotFound,
        _ => SandboxStoreError::Corrupt(error.to_string()),
    })?;
    Ok(AgentProvenanceSnapshot {
        resource,
        creation: state.domain.agent_creation_provenance.get(id).cloned(),
        first_log: state
            .domain
            .agent_logs
            .get(id)
            .and_then(|logs| logs.first())
            .cloned(),
    })
}

pub(super) fn creation_record(
    state: &State,
    admission: &crate::sandbox::store::AgentAdmission,
    agent: &Agent,
    parent: &Sandbox,
    initiation: Option<&crate::trigger_domain::LaunchInitiation>,
) -> Result<crate::sandbox::AgentCreationProvenance, SandboxStoreError> {
    let owner = match state.resource_policies.get(&parent.id) {
        Some(policy) => {
            policy
                .personal_owner_of(parent)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            policy.owner.clone()
        }
        None => crate::resource_access::ResourceOwner::Person {
            subject: parent.owner.clone(),
        },
    };
    match initiation {
        Some(initiation) => crate::sandbox::AgentCreationProvenance::for_trigger_admission(
            admission, initiation, agent, parent, owner,
        ),
        None => crate::sandbox::AgentCreationProvenance::for_admission(
            agent,
            parent,
            owner,
            admission.created_by.as_ref(),
        ),
    }
}

#[async_trait::async_trait]
impl crate::sandbox::store::AgentProvenanceBackfillStore for InMemorySandboxStore {
    async fn scan_agent_provenance_backfill(
        &self,
        page: &PageRequest,
    ) -> Result<Page<AgentId>, SandboxStoreError> {
        PageRequest::new(page.limit, page.cursor.clone())?;
        let state = self.lock();
        let mut ids: Vec<_> = state
            .domain
            .agents
            .keys()
            .filter(|id| {
                page.cursor
                    .as_deref()
                    .is_none_or(|cursor| id.as_str() > cursor)
            })
            .cloned()
            .collect();
        ids.sort();
        let next = (ids.len() > usize::from(page.limit))
            .then(|| ids[usize::from(page.limit) - 1].to_string());
        ids.truncate(usize::from(page.limit));
        Ok(Page { items: ids, next })
    }

    async fn backfill_agent_provenance(
        &self,
        id: &AgentId,
    ) -> Result<crate::sandbox::store::ProvenanceBackfillOutcome, SandboxStoreError> {
        use crate::sandbox::store::ProvenanceBackfillOutcome;
        let mut state = self.lock();
        let snapshot = snapshot(&state, id)?;
        let provenance = snapshot.creation_provenance(id)?;
        if snapshot.creation.is_some() {
            return Ok(ProvenanceBackfillOutcome::Retained);
        }
        state
            .domain
            .agent_creation_provenance
            .insert(id.clone(), provenance);
        Ok(ProvenanceBackfillOutcome::Recorded)
    }
}
