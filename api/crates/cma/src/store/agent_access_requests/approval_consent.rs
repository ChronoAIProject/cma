//! Provider evidence belongs to the approval and survives request lease writes.
use super::*;
use cma_auth::auth::owner_renewal_rules::{
    renewal_parent_write_applied, retain_renewal_approval_evidence, retained_approval_positions,
};
use layer2_core::sandbox::Sandbox;
use mongodb::bson::{self, Bson, Document};

// The Sandbox owner is fenced in the same transaction as the approval. All
// serving versions update the parent with field-level writes, whereas old
// access workers replace the entire request envelope on every claim.
const CONSENTS: &str = "service_access_approval_consents";

// formal: blocked — Encode the observed owner and revision in the MongoDB parent selector. | renewal_evidence_retention
fn parent_filter(sandbox: &Sandbox) -> Result<Document, AgentAccessError> {
    let revision = i64::try_from(sandbox.revision).map_err(|_| AgentAccessError::Unavailable)?;
    Ok(crate::store::work_schema::query(doc! {
        "_id": sandbox.id.as_str(),
        "owner": sandbox.owner.as_str(),
        "revision": revision,
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
    }))
}

// formal: blocked — Decode the optional parent evidence map, refusing malformed BSON. | owner_renewal_rules::may_renew_approved_scope
fn read_consents(row: &Document) -> Result<Option<&Document>, AgentAccessError> {
    match row.get(CONSENTS) {
        None => Ok(None),
        Some(Bson::Document(consents)) => Ok(Some(consents)),
        Some(_) => Err(AgentAccessError::Unavailable),
    }
}

// formal: blocked — Read IDs and retain the complete current and pending approval map in the fenced Sandbox transaction. | MongoDB session and BSON | retained_approval_positions selects the exact existing pairs before the new evidence is inserted. | renewal_evidence_retention
pub(super) async fn record(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    approval: &AgentAccessRecord,
    provider_id: Option<Option<[u8; 16]>>,
    session: &mut ClientSession,
) -> TxResult<()> {
    let Some(provider_id) = provider_id else {
        return Ok(());
    };
    let parent = parent_filter(sandbox)?;
    let row = store
        .sandboxes
        .find_one(parent.clone())
        .projection(doc! { CONSENTS: 1 })
        .session(&mut *session)
        .await?
        .ok_or(AgentAccessError::Conflict)?;
    let mut consents = read_consents(&row)?.cloned().unwrap_or_default();
    let recorded_ids: Vec<_> = consents.keys().cloned().collect();
    if retain_renewal_approval_evidence(&approval.id, None, &recorded_ids) {
        return Err(AgentAccessError::Conflict.into());
    }
    if !recorded_ids.is_empty() {
        // Only the current chain leaf and in-progress requests can supply the
        // owner of this scope or publish its successor. The parent write
        // serializes this pruning against an approval that publishes a scope.
        let current = authority::current_consent_in_session(store, sandbox, session).await?;
        let mut cursor = store
            .agent_access_requests
            .find(doc! {
                "_id": { "$in": recorded_ids },
                "record.requester.sandbox_id": sandbox.id.as_str(),
                "record.phase": { "$in": ACTIVE },
            })
            .projection(doc! { "_id": 1 })
            .session(&mut *session)
            .await?;
        let mut pending = Vec::new();
        while let Some(row) = cursor.next(&mut *session).await {
            pending.push(
                row?.get_str("_id")
                    .map_err(|_| AgentAccessError::Unavailable)?
                    .to_owned(),
            );
        }
        let mut entries: Vec<_> = consents.into_iter().collect();
        let ids: Vec<_> = entries.iter().map(|(id, _)| id.as_str()).collect();
        let retained = retained_approval_positions(
            &ids,
            current.as_ref().map(|approval| approval.id.as_str()),
            &pending,
        );
        consents = retained
            .into_iter()
            .map(|position| std::mem::replace(&mut entries[position], (String::new(), Bson::Null)))
            .collect();
    }
    consents.insert(
        &approval.id,
        bson::serialize_to_bson(&provider_id).map_err(|_| AgentAccessError::Unavailable)?,
    );
    let written = store
        .sandboxes
        .update_one(parent, doc! { "$set": { CONSENTS: consents } })
        .session(session)
        .await?;
    if !renewal_parent_write_applied(written.matched_count) {
        return Err(AgentAccessError::Conflict.into());
    }
    Ok(())
}

// formal: blocked — Match the claim's Sandbox revision before reading its approval chain. | owner_renewal_rules::may_renew_approved_scope
pub(super) async fn read_parent(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    session: &mut ClientSession,
) -> TxResult<Document> {
    Ok(store
        .sandboxes
        .find_one(parent_filter(sandbox)?)
        .projection(doc! { CONSENTS: 1 })
        .session(session)
        .await?
        .ok_or(AgentAccessError::Unavailable)?)
}

// formal: blocked — Decode the exact approval's immutable parent evidence. | owner_renewal_rules::may_renew_approved_scope
pub(super) fn read(
    parent: &Document,
    approval_id: &str,
) -> Result<Option<Option<[u8; 16]>>, AgentAccessError> {
    read_consents(parent)?
        .and_then(|consents| consents.get(approval_id))
        .map(|value| bson::deserialize_from_bson(value.clone()))
        .transpose()
        .map_err(|_| AgentAccessError::Unavailable)
}

#[cfg(test)]
#[path = "approval_consent_tests.rs"]
mod tests;
