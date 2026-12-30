//! Locate the exact consent which committed or renewed the current scope.
use super::*;
use futures_util::TryStreamExt;
use layer2_core::sandbox::{Sandbox, SandboxStatus};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn valid_owner_authorization(value: &AgentAuthorizationRevision) -> bool {
    if value.policy_revision == 0
        || value.grant_revision.is_some()
        || value.replay_principal.is_some()
        || value.authority_id.chars().any(char::is_control)
    {
        return false;
    }
    if let Some(id) = value.authority_id.strip_prefix("personal:") {
        return !id.is_empty();
    }
    value
        .authority_id
        .strip_prefix("owner-api:")
        .and_then(|id| id.split_once(':'))
        .is_some_and(|(id, expiry)| {
            id.len() == 64
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
                && expiry.parse::<u64>().is_ok_and(|seconds| seconds > 0)
        })
}

fn scope_filter(sandbox: &Sandbox) -> Result<mongodb::bson::Document, AgentAccessError> {
    let floor = i64::try_from(sandbox.credential.service_access_generation_floor())
        .map_err(|_| AgentAccessError::Invalid)?;
    Ok(doc! {
        "record.requester.sandbox_id":sandbox.id.as_str(),
        "record.progress.grant_generation_floor":floor,
    })
}

// A unique linked chain makes selection independent of clock order. A fork,
// missing ancestor or cycle fails closed, including after a process restart.
fn latest_consent(
    records: Vec<AgentAccessRecord>,
    sandbox: &Sandbox,
) -> Result<Option<AgentAccessRecord>, AgentAccessError> {
    if records.is_empty() {
        return Ok(None);
    }
    let mut by_id = BTreeMap::new();
    let mut parents = BTreeSet::new();
    for record in records {
        if record.requester.owner != sandbox.owner
            || record.requester.sandbox_id != sandbox.id
            || record.approved_services()? != sandbox.credential.effective_reaches()
            || record.progress.grant_generation_floor
                != Some(sandbox.credential.service_access_generation_floor())
            || record
                .progress
                .renewed_from
                .as_ref()
                .is_some_and(|id| !parents.insert(id.clone()))
            || by_id.insert(record.id.clone(), record).is_some()
        {
            return Err(AgentAccessError::Invalid);
        }
    }
    let leaves: Vec<_> = by_id.keys().filter(|id| !parents.contains(*id)).collect();
    let [leaf] = leaves.as_slice() else {
        return Err(AgentAccessError::Invalid);
    };
    let latest = by_id.get(*leaf).ok_or(AgentAccessError::Invalid)?;
    let mut current = latest;
    let mut seen = BTreeSet::new();
    loop {
        if !seen.insert(&current.id) {
            return Err(AgentAccessError::Invalid);
        }
        let Some(parent) = &current.progress.renewed_from else {
            break;
        };
        current = by_id.get(parent).ok_or(AgentAccessError::Invalid)?;
    }
    if seen.len() != by_id.len() {
        return Err(AgentAccessError::Invalid);
    }
    Ok(Some(latest.clone()))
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
            let provider_consent_id = if authorization.authority_id.starts_with("owner-api:") {
                approval_consent::read(&parent, &record.id)?
            } else {
                None
            };
            Ok(Some(CredentialScopeApproval {
                authority: authorization.clone(),
                approved_at: record.approved_at,
                provider_consent_id,
            }))
        })
    }

    /// Project only the live Agent that can renew the existing approval chain.
    // formal: blocked — Read the retained scope and exact Agent in the owner's snapshot. | owner_renewal_rules::approval_bearer_route
    pub(in crate::store) async fn renewal_approval_agent(
        &self,
        sandbox: &Sandbox,
        session: &mut ClientSession,
    ) -> Result<Option<AgentId>, Error> {
        if sandbox.credential.service_access_generation_floor() == 0 {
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
        if !previous.phase.terminal()
            || sandbox.in_flight_operation().is_some()
            || !matches!(&previous.decision, Some(AgentAccessDecision::Approved { authorization, .. })
                if authorization.authority_id.starts_with("owner-api:"))
        {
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
        Ok((agent.status.is_live()
            && agent.id == *id
            && agent.sandbox_id == sandbox.id
            && agent.owner == sandbox.owner
            && agent.created_at == previous.requester.creation.agent_created_at
            && agent.requested_stop_reason.is_none()
            && agent.conversation.conversation_id.as_ref()
                == Some(&previous.requester.conversation))
        .then(|| id.clone()))
    }
}

// formal: blocked — Read one approval chain under the caller's MongoDB snapshot. | owner_renewal_rules::may_renew_approved_scope
pub(super) async fn current_consent_in_session(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    session: &mut ClientSession,
) -> TxResult<Option<AgentAccessRecord>> {
    if sandbox.credential.service_access_generation_floor() == 0 {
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
    let api = matches!(&next.decision, Some(AgentAccessDecision::Approved { authorization, .. })
        if authorization.authority_id.starts_with("owner-api:"));
    let unsettled = sandbox.needs_service_access_credential()
        || sandbox.credential.pending.is_some()
        || !sandbox.credential.revoke_debt.is_empty();
    if !(api && unsettled) {
        let row = store
            .sandboxes
            .find_one(doc! { "_id": sandbox.id.as_str() })
            .projection(doc! { "credential_renewal": 1, "credential_maintenance": 1 })
            .session(&mut *session)
            .await?
            .ok_or(AgentAccessError::NotFound)?;
        if !row.contains_key("credential_maintenance")
            && !crate::store::work_schema::credential_maintenance::renewal_has_hold(&row, sandbox)
                .map_err(|_| AgentAccessError::Unavailable)?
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
