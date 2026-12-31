//! Locate the exact consent which committed or renewed the current scope.
use super::*;
use cma_auth::auth::owner_renewal_rules::{
    renewal_agent_is_original, renewal_approval_can_offer_agent, renewal_continuation,
    RenewalAgentLineage, RenewalContinuation,
};
use futures_util::TryStreamExt;
use layer2_core::sandbox::{Sandbox, SandboxStatus};
use std::collections::{BTreeMap, BTreeSet};

#[path = "consent_chain.rs"]
mod consent_chain;
use consent_chain::{consent_row_allows, read_consent_chain, select_consent_leaf, ConsentRowCheck};

pub(super) use cma_core_store::agent_access_requests::valid_owner_authorization;

fn scope_filter(sandbox: &Sandbox) -> Result<mongodb::bson::Document, AgentAccessError> {
    let floor = i64::try_from(sandbox.credential.service_access_generation_floor())
        .map_err(|_| AgentAccessError::Invalid)?;
    Ok(doc! {
        "record.requester.sandbox_id":sandbox.id.as_str(),
        "record.progress.grant_generation_floor":floor,
    })
}

// formal: core — Project exact custody and linked record indices for consent selection. | AgentAccessRecord, BTreeMap and BTreeSet | Preserve the first invalid record or approval error. | store::agent_access_requests::authority::consent_chain::select_consent_leaf
fn latest_consent(
    mut records: Vec<AgentAccessRecord>,
    sandbox: &Sandbox,
) -> Result<Option<AgentAccessRecord>, AgentAccessError> {
    let mut by_id = BTreeMap::new();
    let mut used_parents = BTreeSet::new();
    for (index, record) in records.iter().enumerate() {
        if !consent_row_allows(ConsentRowCheck::Custody {
            same_owner: record.requester.owner == sandbox.owner,
            same_sandbox: record.requester.sandbox_id == sandbox.id,
        }) {
            return Err(AgentAccessError::Invalid);
        }
        if !consent_row_allows(ConsentRowCheck::Scope {
            same_services: record.approved_services()? == sandbox.credential.effective_reaches(),
            stored_floor: record.progress.grant_generation_floor,
            current_floor: sandbox.credential.service_access_generation_floor(),
        }) {
            return Err(AgentAccessError::Invalid);
        }
        if !consent_row_allows(ConsentRowCheck::Links {
            repeated_parent: record
                .progress
                .renewed_from
                .as_deref()
                .is_some_and(|id| !used_parents.insert(id)),
            duplicate_id: by_id.insert(record.id.as_str(), index).is_some(),
        }) {
            return Err(AgentAccessError::Invalid);
        }
    }
    let parents: Vec<_> = records
        .iter()
        .map(|record| {
            record
                .progress
                .renewed_from
                .as_deref()
                .map(|id| by_id.get(id).copied().unwrap_or(records.len()))
        })
        .collect();
    let leaf = select_consent_leaf(&parents).map_err(|()| AgentAccessError::Invalid)?;
    Ok(leaf.map(|index| records.swap_remove(index)))
}

pub(crate) struct CredentialScopeApproval {
    pub(crate) authority: AgentAuthorizationRevision,
    pub(crate) approved_at: Option<String>,
    pub(crate) provider_consent_id: Option<Option<[u8; 16]>>,
}

impl MongoSandboxStore {
    pub(crate) async fn credential_scope_authorization(
        &self,
        sandbox: &Sandbox,
    ) -> Result<Option<AgentAuthorizationRevision>, AgentAccessError> {
        if sandbox.credential.service_access_generation_floor() == 0 {
            return Ok(None);
        }
        let rows: Vec<_> = self
            .agent_access_requests
            .find(scope_filter(sandbox)?)
            .await
            .map_err(|_| AgentAccessError::Unavailable)?
            .try_collect()
            .await
            .map_err(|_| AgentAccessError::Unavailable)?;
        let records = rows.iter().map(read).collect::<Result<Vec<_>, _>>()?;
        let Some(record) = latest_consent(records, sandbox)? else {
            return Ok(None); // Historical grants retain owner login custody.
        };
        let Some(AgentAccessDecision::Approved { authorization, .. }) = record.decision else {
            return Err(AgentAccessError::Forbidden);
        };
        Ok(Some(authorization))
    }

    pub(crate) async fn credential_scope_approval(
        &self,
        sandbox: &Sandbox,
    ) -> Result<Option<CredentialScopeApproval>, AgentAccessError> {
        transaction!(self, session, {
            // The claim can predate this snapshot. In that case an old scope's
            // evidence may already have been pruned by a newer approval.
            let parent = approval_consent::read_parent(self, sandbox, session).await?;
            let Some(record) = current_consent_in_session(self, sandbox, session).await? else {
                return Ok(None);
            };
            let Some(AgentAccessDecision::Approved { authorization, .. }) = &record.decision else {
                return Err(AgentAccessError::Forbidden.into());
            };
            let provider_consent_id = approval_consent::read(&parent, &record.id)?;
            Ok(Some(CredentialScopeApproval {
                authority: authorization.clone(),
                approved_at: record.approved_at,
                provider_consent_id,
            }))
        })
    }

    /// Project only the live Agent that can renew the existing approval chain.
    // formal: blocked — Apply the consent-chain and Agent eligibility rules using one snapshot. | mongodb::ClientSession and SessionCursor | The driver supplies the rows in the caller's transaction. | mongo_expired_scope_consent_recovers_pending_rotation_without_rewriting_audit
    pub(in crate::store) async fn renewal_approval_agent(
        &self,
        sandbox: &Sandbox,
        session: &mut ClientSession,
    ) -> Result<Option<AgentId>, Error> {
        if !read_consent_chain(sandbox.credential.service_access_generation_floor()) {
            return Ok(None);
        }
        let read_error = |_| Error::Domain(AgentAccessError::Unavailable);
        let mut cursor = self
            .agent_access_requests
            .find(scope_filter(sandbox).map_err(read_error)?)
            .session(&mut *session)
            .await?;
        let mut records = Vec::new();
        while let Some(value) = cursor.next(&mut *session).await {
            records.push(read(&value?).map_err(read_error)?);
        }
        let Some(previous) = latest_consent(records, sandbox).map_err(read_error)? else {
            return Ok(None);
        };
        let approval_authority = match &previous.decision {
            Some(AgentAccessDecision::Approved { authorization, .. }) => {
                Some(authorization.authority_id.as_bytes())
            }
            _ => None,
        };
        if !renewal_approval_can_offer_agent(
            previous.phase.terminal(),
            sandbox.in_flight_operation().is_some(),
            approval_authority,
        ) {
            return Ok(None);
        }
        let id = &previous.requester.agent_id;
        let Some(row) = self.agents
            .find_one(doc! {"_id": id.as_str(), "owner": sandbox.owner.as_str(), "sandbox_id": sandbox.id.as_str()})
            .session(&mut *session)
            .await?
        else {
            return Ok(None);
        };
        let agent = crate::store::agents::read_agent(&row)
            .map_err(|_| Error::Domain(AgentAccessError::Unavailable))?;
        let requester = &previous.requester;
        Ok(renewal_agent_is_original(
            agent.status.is_live(),
            agent.requested_stop_reason.is_some(),
            RenewalAgentLineage {
                agent: id.as_str(),
                sandbox: requester.sandbox_id.as_str(),
                owner: requester.owner.as_str(),
                created_at: &requester.creation.agent_created_at,
                conversation: Some(&requester.conversation),
            },
            RenewalAgentLineage {
                agent: agent.id.as_str(),
                sandbox: agent.sandbox_id.as_str(),
                owner: agent.owner.as_str(),
                created_at: &agent.created_at,
                conversation: agent.conversation.conversation_id.as_deref(),
            },
        )
        .then(|| id.clone()))
    }
}

// formal: blocked — Apply the consent-chain rule to rows in the caller's snapshot. | mongodb::ClientSession and SessionCursor | The driver supplies the rows in the caller's transaction. | mongo_expired_scope_consent_recovers_pending_rotation_without_rewriting_audit
pub(super) async fn current_consent_in_session(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    session: &mut ClientSession,
) -> TxResult<Option<AgentAccessRecord>> {
    if !read_consent_chain(sandbox.credential.service_access_generation_floor()) {
        return Ok(None);
    }
    let mut cursor = store
        .agent_access_requests
        .find(scope_filter(sandbox)?)
        .session(&mut *session)
        .await?;
    let mut records = Vec::new();
    while let Some(value) = cursor.next(&mut *session).await {
        records.push(read(&value?)?);
    }
    Ok(latest_consent(records, sandbox)?)
}

pub(super) async fn renew_current_scope(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    next: &mut AgentAccessRecord,
    session: &mut ClientSession,
) -> TxResult<()> {
    let Some(scope) = &sandbox.credential.service_scope else {
        return Ok(());
    };
    if next.approved_services()? != scope.services {
        return Ok(());
    }
    let authority = match &next.decision {
        Some(AgentAccessDecision::Approved { authorization, .. }) => {
            Some(authorization.authority_id.as_bytes())
        }
        _ => None,
    };
    let needs_key = sandbox.needs_service_access_credential();
    let pending_key = sandbox.credential.pending.is_some();
    let revoke_debt = !sandbox.credential.revoke_debt.is_empty();
    if renewal_continuation(authority, needs_key, pending_key, revoke_debt, None)
        == RenewalContinuation::ReadMaintenance
    {
        let row = store
            .sandboxes
            .find_one(doc! { "_id": sandbox.id.as_str() })
            .projection(doc! { "credential_renewal": 1, "credential_maintenance": 1 })
            .session(&mut *session)
            .await?
            .ok_or(AgentAccessError::NotFound)?;
        let claim = row.contains_key("credential_maintenance");
        let hold = !claim
            && crate::store::work_schema::credential_maintenance::renewal_has_hold(&row, sandbox)
                .map_err(|_| AgentAccessError::Unavailable)?;
        if renewal_continuation(
            authority,
            needs_key,
            pending_key,
            revoke_debt,
            Some((claim, hold)),
        ) == RenewalContinuation::Ordinary
        {
            return Ok(());
        }
    }
    let Some(previous) = current_consent_in_session(store, sandbox, session).await? else {
        return Ok(());
    };
    if !matches!(&previous.decision, Some(AgentAccessDecision::Approved { authorization, .. }) if authorization.authority_id.starts_with("owner-api:"))
    {
        return Ok(());
    }
    if !previous.phase.terminal()
        || sandbox.status != SandboxStatus::Active
        || sandbox.in_flight_operation().is_some()
        || previous.requester.creation != next.requester.creation
        || previous.requester.conversation != next.requester.conversation
        || next.requester.runtime.provision_generation.is_none()
    {
        return Err(AgentAccessError::Conflict.into());
    }
    // The caller has independently revalidated owner identity, exact services
    // and backing routes. Reauthorize pending renewal/revocation without a new
    // scope revision (which requires the previous rotation to have settled).
    next.phase = AgentAccessPhase::Updating;
    next.expected_scope_revision = Some(
        scope
            .revision
            .checked_sub(1)
            .ok_or(AgentAccessError::Invalid)?,
    );
    next.progress = AgentAccessProgress {
        renewed_from: Some(previous.id),
        grant_generation_floor: Some(scope.credential_generation_floor),
        sandbox_operation_fence: Some(
            super::grant::read_sandbox_operation_fence(store, &sandbox.id, session).await?,
        ),
        hot_update: Some(AgentAccessHotUpdate {
            runtime: next.requester.runtime.clone(),
            lifecycle_next_authority: sandbox.lifecycle.next_authority,
        }),
        ..Default::default()
    };
    store
        .sandboxes
        .update_one(
            doc! {
                "_id": sandbox.id.as_str(),
                "owner": sandbox.owner.as_str(),
            },
            crate::store::work_schema::credential_maintenance::renewal_wake_update(),
        )
        .session(session)
        .await?;
    Ok(())
}

#[cfg(test)]
#[path = "authority_tests.rs"]
mod tests;
