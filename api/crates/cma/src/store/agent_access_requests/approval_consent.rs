//! Provider evidence belongs to the approval and survives request lease writes.
use super::*;
use layer2_core::sandbox::Sandbox;
use mongodb::bson::{self, Bson, Document};
use std::collections::BTreeSet;

// The Sandbox owner is fenced in the same transaction as the approval. All
// serving versions update the parent with field-level writes, whereas old
// access workers replace the entire request envelope on every claim.
const CONSENTS: &str = "service_access_approval_consents";

// formal: blocked — Decode the optional parent evidence map, refusing malformed BSON. | owner_renewal_rules::may_renew_approved_scope
fn read_consents(row: &Document) -> Result<Option<&Document>, AgentAccessError> {
    match row.get(CONSENTS) {
        None => Ok(None),
        Some(Bson::Document(consents)) => Ok(Some(consents)),
        Some(_) => Err(AgentAccessError::Unavailable),
    }
}

// formal: blocked — Add evidence within approval admission and retain eligible approvals in the same snapshot. | owner_renewal_rules::may_renew_approved_scope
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
    let parent = doc! {
        "_id": approval.requester.sandbox_id.as_str(),
        "owner": approval.requester.owner.as_str(),
    };
    let row = store
        .sandboxes
        .find_one(parent.clone())
        .projection(doc! { CONSENTS: 1 })
        .session(&mut *session)
        .await?
        .ok_or(AgentAccessError::Conflict)?;
    let mut consents = read_consents(&row)?.cloned().unwrap_or_default();
    if consents.contains_key(&approval.id) {
        return Err(AgentAccessError::Conflict.into());
    }

    if !consents.is_empty() {
        // Only the current chain leaf and in-progress requests can supply the
        // owner of this scope or publish its successor. The parent write
        // serializes this pruning against an approval that publishes a scope.
        let mut live_ids = BTreeSet::new();
        if let Some(current) =
            authority::current_consent_in_session(store, sandbox, session).await?
        {
            live_ids.insert(current.id);
        }
        let mut cursor = store
            .agent_access_requests
            .find(doc! {
                "_id": { "$in": consents.keys().map(String::as_str).collect::<Vec<_>>() },
                "record.requester.sandbox_id": sandbox.id.as_str(),
                "record.phase": { "$in": ACTIVE },
            })
            .projection(doc! { "_id": 1 })
            .session(&mut *session)
            .await?;
        while let Some(row) = cursor.next(&mut *session).await {
            live_ids.insert(
                row?.get_str("_id")
                    .map_err(|_| AgentAccessError::Unavailable)?
                    .to_owned(),
            );
        }
        consents = consents
            .into_iter()
            .filter(|(id, _)| live_ids.contains(id))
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
    if written.matched_count != 1 {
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
    let revision = i64::try_from(sandbox.revision).map_err(|_| AgentAccessError::Unavailable)?;
    Ok(store
        .sandboxes
        .find_one(crate::store::work_schema::query(doc! {
            "_id": sandbox.id.as_str(),
            "owner": sandbox.owner.as_str(),
            "revision": revision,
            "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        }))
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
