//! Validate an allocation event directly from the driver's borrowed BSON bytes.

use crate::{
    raw_allocation_rules::{
        raw_allocation_field, raw_allocation_identity, raw_allocation_insert,
        raw_allocation_schema, AllocationEventIdentity, RawAllocationIdentity,
    },
    sandbox_usage::UsageEvent,
};
use mongodb::bson::{self, RawBsonRef, RawDocument};

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("usage event envelope or record is invalid")]
pub struct RawAllocationError;

// formal: core — Bind MongoDB's original typed envelope fields to the actual decoded event. | raw_allocation_rules::raw_allocation_identity
pub fn read(document: &RawDocument, schema_version: i64) -> Result<UsageEvent, RawAllocationError> {
    let mut fields = [None; 8];
    for element in document {
        let (key, value) = element.map_err(|_| RawAllocationError)?;
        let Some(position) = raw_allocation_field(key.as_str()) else {
            // Additional metadata must still be valid BSON, including nested values.
            let _ = bson::Bson::try_from(value).map_err(|_| RawAllocationError)?;
            continue;
        };
        fields[position] =
            Some(raw_allocation_insert(&fields[position], value).ok_or(RawAllocationError)?);
    }

    let version = match fields[0] {
        Some(RawBsonRef::Int32(version)) => Some(i64::from(version)),
        Some(RawBsonRef::Int64(version)) => Some(version),
        _ => None,
    };
    if !raw_allocation_schema(version, schema_version) {
        return Err(RawAllocationError);
    }

    let record = fields[1]
        .and_then(RawBsonRef::as_document)
        .ok_or(RawAllocationError)?;
    let event: UsageEvent =
        bson::deserialize_from_slice(record.as_bytes()).map_err(|_| RawAllocationError)?;
    let id = event.transaction_id();
    let retained = RawAllocationIdentity {
        id: fields[2].and_then(RawBsonRef::as_str),
        owner: fields[3].and_then(RawBsonRef::as_str),
        sandbox: fields[4].and_then(RawBsonRef::as_str),
        revision: fields[5].and_then(RawBsonRef::as_i64),
        started_at: fields[6].and_then(RawBsonRef::as_i64),
        ended_at: fields[7].and_then(RawBsonRef::as_i64),
    };
    let expected = AllocationEventIdentity {
        id: &id,
        owner: event.owner.as_str(),
        sandbox: event.sandbox_id.as_str(),
        revision: event.revision,
        started_at: event.started_at,
        ended_at: event.ended_at,
    };
    if !raw_allocation_identity(&expected, &retained) {
        return Err(RawAllocationError);
    }
    Ok(event)
}
