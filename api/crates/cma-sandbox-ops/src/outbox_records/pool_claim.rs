//! Check the payload of a Pool Claim cleanup against the operation that recorded it.

use layer2_core::warm_pool::SYSTEM_WARM_POOL_OWNER_ID;

use super::*;
use crate::outbox_record_rules::{identities_valid, resource_is_sandbox};
use crate::pool_cleanup_rules::{pool_guard_payload, GuardRefusal, PoolClaimIdentity};

pub trait PoolClaimCleanupPayloadExt {
    fn validate(&self, origin: &Origin) -> Result<(), WriterError>;
    fn identity(&self) -> PoolClaimIdentity<'_>;
}

impl PoolClaimCleanupPayloadExt for PoolClaimCleanupPayload {
    // formal: core — Check the required and the recorded optional names, then name the refusal. | pool_cleanup_rules::pool_guard_payload
    fn validate(&self, origin: &Origin) -> Result<(), WriterError> {
        let required_valid = identities_valid(&[
            &self.claim_key,
            &self.pool_id,
            &self.claim_name,
            &self.sandbox_id,
        ]);
        let optional: Vec<&str> = [
            &self.claim_uid,
            &self.last_known_sandbox_name,
            &self.last_known_sandbox_uid,
            &self.last_known_pvc_uid,
        ]
        .into_iter()
        .filter_map(|value| value.as_deref())
        .collect();
        let optional_valid = identities_valid(&optional);
        pool_guard_payload(
            resource_is_sandbox(&origin.resource),
            required_valid,
            self.sandbox_id == origin.sandbox_id.as_str(),
            self.is_prepared_refill,
            origin.owner_id.as_str() == SYSTEM_WARM_POOL_OWNER_ID,
            optional_valid,
        )
        .map_err(|reason| {
            WriterError::Invalid(match reason {
                GuardRefusal::Origin => "pool claim cleanup requires sandbox origin",
                GuardRefusal::Identity => "empty or malformed identity",
                GuardRefusal::Sandbox => "pool claim sandbox mismatch",
                GuardRefusal::Owner => "prepared refill must use system owner",
            })
        })
    }

    // formal: no decision — Borrow the five compared fields.
    fn identity(&self) -> PoolClaimIdentity<'_> {
        PoolClaimIdentity {
            claim_key: &self.claim_key,
            pool_id: &self.pool_id,
            claim_name: &self.claim_name,
            sandbox_id: &self.sandbox_id,
            prepared: self.is_prepared_refill,
        }
    }
}
