//! BSON claim namespaces and checked deadlines for durable title coordination.
use std::time::SystemTime;

use super::mutation::rules::{
    title_claim_millis, title_lease_namespace, title_regeneration_envelope, RegenerationLeaseField,
    TitleLeaseNamespace,
};
use super::{clear_claim, insert_claim, read_claim, ClaimFields, StoredClaim};
use layer2_core::sandbox::{AgentTitleClaim, AgentTitleStoreError, StoredAgentTitle};
use mongodb::bson::{Bson, DateTime, Document};

// Legacy readers reject a stored title beside the original title_lease_* fields.
// The separate top-level envelope is ignored by those readers, even after a crash.
pub(super) use super::mutation::rules::REGENERATION_LEASE;

// formal: core — Read a regeneration lease only beside a fallback title; a value of another type is corrupt. | BSON document | Pass the field by its stored type beside the stored source. | agent_title_state::mutation::rules::title_regeneration_envelope
pub(super) fn regeneration_lease(
    document: &Document,
    stored: Option<&StoredAgentTitle>,
) -> Result<Option<StoredClaim>, AgentTitleStoreError> {
    // An older writer can leave this unknown envelope behind when it sets a user
    // title. The canonical title wins and fences that stale regeneration claim.
    let field = lease_field(document.get(REGENERATION_LEASE));
    match title_regeneration_envelope(stored.map(|title| title.source.into()), field)
        .map_err(|()| AgentTitleStoreError::Corrupt)?
    {
        Some(lease) => read_claim(lease, ClaimFields::lease()),
        None => Ok(None),
    }
}

// formal: blocked — Name the type of the regeneration field and borrow its document. | BSON value | The verifier does not see the value; the test stores every BSON type in the column. | title_mutation::each_stored_type_is_read_by_its_column
fn lease_field(stored: Option<&Bson>) -> RegenerationLeaseField<&Document> {
    match stored {
        None | Some(Bson::Null) => RegenerationLeaseField::Empty,
        Some(Bson::Document(lease)) => RegenerationLeaseField::Document(lease),
        Some(_) => RegenerationLeaseField::Malformed,
    }
}

// formal: core — Write a lease to the top-level columns or below the regeneration field and clear the other place. | BSON document | Write and clear the claim columns in the selected place. | agent_title_state::mutation::rules::title_lease_namespace
pub(super) fn write_lease(fields: &mut Document, claim: &AgentTitleClaim, regenerating: bool) {
    match title_lease_namespace(regenerating) {
        TitleLeaseNamespace::Regeneration { parent } => {
            let mut lease = Document::new();
            insert_claim(&mut lease, ClaimFields::lease(), claim);
            clear_claim(fields, ClaimFields::lease());
            fields.insert(parent, lease);
        }
        TitleLeaseNamespace::Ordinary { clear } => {
            insert_claim(fields, ClaimFields::lease(), claim);
            fields.insert(clear, Bson::Null);
        }
    }
}

// formal: core — Find a lease in the top-level columns or below the regeneration field. | BSON document | Prefix each key with the selected parent. | agent_title_state::mutation::rules::title_lease_namespace
pub(super) fn lease_filter(fields: Document, regenerating: bool) -> Document {
    match title_lease_namespace(regenerating) {
        TitleLeaseNamespace::Regeneration { parent } => fields
            .into_iter()
            .map(|(key, value)| (format!("{parent}.{key}"), value))
            .collect(),
        TitleLeaseNamespace::Ordinary { .. } => fields,
    }
}

// formal: core — Convert the present and the end of a claim, the present first. | BSON DateTime and SystemTime | Convert both times in order and return the first refusal. | agent_title_state::mutation::rules::title_claim_millis
pub fn checked_claim_times(
    now: SystemTime,
    expires_at: SystemTime,
) -> Result<(DateTime, DateTime), AgentTitleStoreError> {
    let now = checked_datetime(now)?;
    let expires_at = checked_datetime(expires_at)?;
    Ok((now, expires_at))
}

// formal: core — Refuse a time before 1970 or beyond the signed milliseconds. | BSON DateTime and SystemTime | Measure the time since 1970 and store the accepted milliseconds. | agent_title_state::mutation::rules::title_claim_millis
fn checked_datetime(time: SystemTime) -> Result<DateTime, AgentTitleStoreError> {
    let millis = time
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_err(|_| AgentTitleStoreError::InvalidClaim)?
        .as_millis();
    let millis = title_claim_millis(millis).ok_or(AgentTitleStoreError::InvalidClaim)?;
    Ok(DateTime::from_millis(millis))
}
