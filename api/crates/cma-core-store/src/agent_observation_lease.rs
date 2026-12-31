//! Read an observation lease from the original BSON envelope.
use layer2_core::{
    ids::AgentId,
    sandbox::{agent_observation::AgentObservationToken, AgentReadError},
};
use mongodb::bson::Document;

pub mod acquisition;
pub mod custody;
pub mod custody_rules;
pub mod observer;
pub mod rules;
use rules::{lease_identity_shape, refresh_within_expiry, supported_version};

/// The stored read custody, one row for each Agent.
pub const COLLECTION: &str = "agent_read_observers_v1";

pub struct Lease {
    pub token: AgentObservationToken,
    pub expires: i64,
}

// formal: core — Decode the retained lease in its exact original order and validate its version, token shape and refresh interval. | BSON getters, standard integer conversion and canonical timestamp parser | Apply the proved version/identity/refresh rules to the actual fields; preserve the original error text and getters. | agent_observation_lease::rules::lease_identity_shape
pub fn read(row: &Document) -> Result<Lease, AgentReadError> {
    let integer = |field| {
        row.get_i64(field)
            .or_else(|_| row.get_i32(field).map(i64::from))
            .map_err(unavailable)
    };
    if !supported_version(integer("document_schema_version")?) {
        return Err(unavailable("unsupported read custody version"));
    }
    let epoch = u64::try_from(integer("epoch")?).map_err(unavailable)?;
    let id = row.get_str("_id").map_err(unavailable)?;
    let created = row.get_str("created_at").map_err(unavailable)?;
    let instance = row.get_str("instance_id").map_err(unavailable)?;
    let expires = row
        .get_datetime("expires_at")
        .map_err(unavailable)?
        .timestamp_millis();
    let next = row
        .get_datetime("next_refresh_at")
        .map_err(unavailable)?
        .timestamp_millis();
    row.get_str("round").map_err(unavailable)?;
    if !lease_identity_shape(epoch, expires, next, id.len(), instance.len())
        || cma_types::seconds_from_rfc3339(created).is_none()
        || !refresh_within_expiry(next, expires)
    {
        return Err(unavailable("invalid read custody"));
    }
    Ok(Lease {
        token: AgentObservationToken {
            agent_id: AgentId(id.into()),
            created_at: created.into(),
            instance_id: instance.into(),
            epoch,
        },
        expires,
    })
}

// formal: blocked — Preserve the original read observation error prefix and payload. | Standard text formatting | The given reason follows one fixed prefix. | agent_observation_lease::refresh_cannot_follow_expiry
fn unavailable(error: impl std::fmt::Display) -> AgentReadError {
    AgentReadError::Unavailable(format!("read observation: {error}"))
}
