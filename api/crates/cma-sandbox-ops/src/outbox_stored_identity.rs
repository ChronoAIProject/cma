//! Verify the immutable debt envelope before using its stored custody fields.

use cma_types::{sandbox_shard_id, CompensationDebtKind};

use crate::outbox_settlement_rules::debt_envelope;
use crate::outbox_stored_identity_rules::{stored_debt_key_matches, stored_debt_shard_matches};

pub trait StoredDebtIdentityPort {
    type Error;

    fn text(&self, field: &'static str) -> Result<&str, Self::Error>;
    fn integer(&self, field: &'static str) -> Result<i64, Self::Error>;
    fn optional_integer(&self, field: &'static str) -> Result<Option<i64>, Self::Error>;
    fn kind(&self) -> Result<CompensationDebtKind, Self::Error>;
    fn fence(&self) -> Result<u64, Self::Error>;
    fn supplemental_key(&self) -> Result<Option<String>, Self::Error>;
    fn native_key(&self, kind: CompensationDebtKind) -> Result<Option<String>, Self::Error>;
    fn historical_key(&self, sandbox: &str, kind: CompensationDebtKind, fence: u64) -> String;
    fn status(&self) -> Result<(), Self::Error>;
    fn invalid_envelope(&self) -> Self::Error;
}

// formal: blocked — The BSON port supplies the exact identity, origin, and field decodes in precedence order. The stored key, shard and debt envelope rules qualify the observed values. | outbox_stored_identity::stored_identity_stops_at_the_first_refusal
pub fn verify_stored_identity<P: StoredDebtIdentityPort>(port: &P) -> Result<(), P::Error> {
    let sandbox = port.text("sandbox_id")?;
    port.text("owner_id")?;
    let kind = port.kind()?;
    let fence = port.fence()?;
    let expected_key = match port.supplemental_key()? {
        Some(key) => key,
        None => match port.native_key(kind)? {
            Some(key) => key,
            None => port.historical_key(sandbox, kind, fence),
        },
    };

    let stored_id = port.text("_id")?;
    if !stored_debt_key_matches(stored_id, &expected_key) {
        return Err(port.invalid_envelope());
    }
    let stored_key = port.text("debt_key")?;
    if !stored_debt_key_matches(stored_key, &expected_key) {
        return Err(port.invalid_envelope());
    }
    let expected_shard = i64::from(sandbox_shard_id(sandbox));
    let shard = port.integer("shard_id")?;
    if !stored_debt_shard_matches(shard, expected_shard) {
        return Err(port.invalid_envelope());
    }
    let attempts = port.integer("attempts")?;
    if !debt_envelope(
        stored_id,
        stored_key,
        &expected_key,
        shard,
        expected_shard,
        attempts,
    ) {
        return Err(port.invalid_envelope());
    }
    port.integer("created_at_ms")?;
    port.optional_integer("mint_dispatched_at_ms")?;
    port.optional_integer("pending_activated_at_ms")?;
    port.integer("next_attempt_at_ms")?;
    port.status()?;
    Ok(())
}
