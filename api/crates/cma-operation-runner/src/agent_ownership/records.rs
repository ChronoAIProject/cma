//! Membership and owner records read and fenced by the MongoDB ownership store.

use super::owner_observation::remaining_lease_ms;
use super::record_rules::{
    member_instance_valid, member_relay_valid, owner_fence_epoch, stored_owner_identity,
    MemberRelay, OwnerFenceRefusal, OwnerRecordRefusal,
};
use super::{Member, OwnershipError, OwnershipLease, OwnershipToken, ReconciliationOwner};
use cma_types::AgentId;
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Document},
    Collection,
};

// formal: core — Read the requested live owners in one query. Keep each row that decodes and whose lease time remaining_lease_ms reports. | mongodb driver and BSON | The query returns only owners that have not expired. | agent_ownership::owner_observation::remaining_lease_ms
pub async fn read_reconciliation_owners(
    owners: &Collection<Document>,
    ids: &[&AgentId],
    require_version: fn(&Document) -> Result<(), String>,
) -> Result<Vec<ReconciliationOwner>, OwnershipError> {
    let ids: Vec<_> = ids.iter().map(|id| id.as_str()).collect();
    let mut rows = owners
        .aggregate([
            doc! {"$match": {
                "_id": {"$in": &ids}, "instance_id": {"$type": "string"},
                "expires_at": {"$type": "date"},
                "$expr": {"$gt": ["$expires_at", "$$NOW"]},
            }},
            doc! {"$project": {
                "document_schema_version": 1, "instance_id": 1, "epoch": 1, "protocol": 1,
                "expires_at": 1, "remaining_ms": {"$subtract": ["$expires_at", "$$NOW"]},
            }},
        ])
        .batch_size(ids.len() as u32 + 1)
        .await
        .map_err(unavailable)?;
    let mut owners = Vec::new();
    while let Some(row) = rows.try_next().await.map_err(unavailable)? {
        let (Ok(lease), Some(remaining_ms)) = (
            owner_from(&row, require_version),
            remaining_lease_ms(row.get_i64("remaining_ms").ok()),
        ) else {
            continue;
        };
        owners.push(ReconciliationOwner {
            token: lease.token,
            remaining_ms,
        });
    }
    Ok(owners)
}

// formal: blocked — Decode BSON under the caller schema validator and apply the existing member record validation. | record_cases::member_record_validates_the_exact_instance_and_relay
pub fn member_from(
    row: &Document,
    require_version: fn(&Document) -> Result<(), String>,
) -> Result<Member, OwnershipError> {
    require_version(row).map_err(invalid)?;
    let member = Member {
        instance_id: row.get_str("_id").map_err(invalid)?.into(),
        protocol: u32::try_from(row.get_i64("protocol").map_err(invalid)?).map_err(invalid)?,
        relay_address: row.get_str("relay_address").map_err(invalid)?.into(),
        expires_at_ms: row
            .get_datetime("expires_at")
            .map_err(invalid)?
            .timestamp_millis(),
        draining: row.get_bool("draining").map_err(invalid)?,
        owned_agents: u32::try_from(row.get_i64("owned_agents").map_err(invalid)?)
            .map_err(invalid)?,
        max_owned_agents: u32::try_from(row.get_i64("max_owned_agents").map_err(invalid)?)
            .map_err(invalid)?,
    };
    validate_member(&member)?;
    Ok(member)
}

// formal: blocked — Apply member_instance_valid before URL parsing, then pass the parsed URL observations to member_relay_valid. | record_cases::member_record_validates_the_exact_instance_and_relay
pub fn validate_member(member: &Member) -> Result<(), OwnershipError> {
    if !member_instance_valid(member.instance_id.as_bytes()) {
        return Err(invalid("invalid instance identity"));
    }
    let address = url::Url::parse(&member.relay_address).map_err(|_| invalid("relay address"))?;
    let relay = MemberRelay {
        address_bytes: member.relay_address.len(),
        scheme: address.scheme(),
        has_host: address.host().is_some(),
        username: address.username(),
        has_password: address.password().is_some(),
        has_query: address.query().is_some(),
        has_fragment: address.fragment().is_some(),
        path: address.path(),
    };
    if !member_relay_valid(relay, member.max_owned_agents) {
        return Err(invalid("invalid membership configuration"));
    }
    Ok(())
}

// formal: blocked — Decode versioned BSON, then apply stored_owner_identity before reading expiry. | record_cases::owner_read_preserves_refusal_priority
pub fn owner_from(
    row: &Document,
    require_version: fn(&Document) -> Result<(), String>,
) -> Result<OwnershipLease, OwnershipError> {
    require_version(row).map_err(invalid)?;
    let token = OwnershipToken {
        agent_id: AgentId(row.get_str("_id").map_err(invalid)?.into()),
        instance_id: row.get_str("instance_id").map_err(invalid)?.into(),
        epoch: u64::try_from(row.get_i64("epoch").map_err(invalid)?).map_err(invalid)?,
        protocol: u32::try_from(row.get_i64("protocol").map_err(invalid)?).map_err(invalid)?,
    };
    stored_owner_identity(&token.instance_id, token.epoch, token.protocol).map_err(|error| {
        match error {
            OwnerRecordRefusal::InvalidIdentity => invalid("invalid ownership token"),
            OwnerRecordRefusal::IncompatibleProtocol => OwnershipError::IncompatibleProtocol,
        }
    })?;
    Ok(OwnershipLease {
        token,
        expires_at_ms: row
            .get_datetime("expires_at")
            .map_err(invalid)?
            .timestamp_millis(),
    })
}

// formal: blocked — Add Mongo's expiry guard to the identity checked by owner_fence_epoch. | record_cases::owner_filter_preserves_signed_epoch_and_refusal_priority
pub fn token_filter(token: &OwnershipToken) -> Result<Document, OwnershipError> {
    let mut filter = token_identity_filter(token)?;
    filter.insert("$expr", doc! {"$gt": ["$expires_at", "$$NOW"]});
    Ok(filter)
}

// formal: blocked — Encode the exact identity fields using the signed epoch from owner_fence_epoch. | acquisition_ops::release_accepts_the_expired_exact_token_and_only_decrements_once
pub(super) fn token_identity_filter(token: &OwnershipToken) -> Result<Document, OwnershipError> {
    let epoch = fence_epoch(token)?;
    Ok(doc! {
        "_id": token.agent_id.as_str(), "instance_id": &token.instance_id,
        "protocol": i64::from(token.protocol),
        "epoch": epoch,
    })
}

// formal: core — Return the signed epoch of a fenceable token, or the original refusal. | OwnershipError | Each refusal keeps its own error. | agent_ownership::record_rules::owner_fence_epoch
pub(super) fn fence_epoch(token: &OwnershipToken) -> Result<i64, OwnershipError> {
    match owner_fence_epoch(token.protocol, token.epoch) {
        Ok(epoch) => Ok(epoch),
        Err(OwnerFenceRefusal::IncompatibleProtocol) => Err(OwnershipError::IncompatibleProtocol),
        Err(OwnerFenceRefusal::Stale) => Err(OwnershipError::Stale),
        Err(OwnerFenceRefusal::EpochOutOfRange) => {
            Err(invalid("out of range integral type conversion attempted"))
        }
    }
}

// formal: no decision — Describe an unavailable store by the original error text.
pub fn unavailable(error: impl std::fmt::Display) -> OwnershipError {
    OwnershipError::Unavailable(error.to_string())
}

// formal: no decision — Describe an invalid record by the original error text.
pub fn invalid(error: impl std::fmt::Display) -> OwnershipError {
    OwnershipError::Invalid(error.to_string())
}
