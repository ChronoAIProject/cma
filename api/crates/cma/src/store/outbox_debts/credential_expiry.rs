//! Validate that expiry evidence covers the entire sealed credential debt.

use super::*;
use layer2_core::sandbox::key_expired_for_retirement;

pub(super) const RECEIPT: &str = "credential_expiry";
pub(super) const EVIDENCE_PREFIX: &str = "credential-expiry:";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ExpiryReceipt {
    pub key: CredentialTarget,
    pub issuance: SealedCredentialIssuance,
    pub expiry_upper_bound_ms: i64,
    pub observed_at_ms: i64,
}

/// The accepted issuance journal records one key. A Mint target can share
/// that key's bound only if the seal links it to the very same issuance.
// formal: blocked — Match the exact decoded key and its sealed issuance under BSON identity. | retirement_expiry_requires_the_accepted_mint
pub(super) fn covered_key(
    authority: &SealedCredentialAuthority,
) -> Option<(&SealedCredentialTargetAuthority, &SealedCredentialIssuance)> {
    let mut keys = authority
        .targets
        .iter()
        .filter(|entry| matches!(entry.target, CredentialTarget::Key { .. }));
    let key = keys.next()?;
    let issuance = key.issuance.as_ref()?;
    let CredentialTarget::Key {
        provider_identity, ..
    } = &key.target
    else {
        return None;
    };
    if keys.next().is_some()
        || !authority.targets.iter().all(|entry| match &entry.target {
            CredentialTarget::Key { .. } => entry == key,
            CredentialTarget::Mint {
                provider_identity: issuer,
                mint_op_id,
                request_digest,
            } => {
                issuer == provider_identity
                    && mint_op_id == &issuance.mint_op_id
                    && request_digest == &issuance.request_digest
                    && entry.issuance.as_ref() == Some(issuance)
            }
        })
    {
        return None;
    }
    Some((key, issuance))
}

// formal: blocked — Decode and match the exact settlement and sealed debt before applying the domain rule. | retirement_expiry_settles_retrying_debt_at_sixty_six_minutes
pub(super) fn valid_receipt(row: &Document, settlement: &Document) -> Result<bool, WriterError> {
    let Some(authority) = decode_sealed_credential_authority(row)? else {
        return Ok(false);
    };
    let Some((key, issuance)) = covered_key(&authority) else {
        return Ok(false);
    };
    let Some(receipt) = optional_document(settlement, RECEIPT)? else {
        return Ok(false);
    };
    let receipt: ExpiryReceipt = decode(receipt)?;
    Ok(settlement.get_str("evidence_id").is_ok_and(|id| {
        id.strip_prefix(EVIDENCE_PREFIX)
            .is_some_and(|id| uuid::Uuid::try_parse(id).is_ok())
    }) && !settlement.contains_key("reservation_finality")
        && !settlement.contains_key("home_group_finality")
        && row.get(LATE_MINT_WATCH_FIELD).is_none()
        && receipt.key == key.target
        && &receipt.issuance == issuance
        && receipt.expiry_upper_bound_ms > 0
        && key_expired_for_retirement(
            Some(receipt.expiry_upper_bound_ms),
            receipt.observed_at_ms,
            integer(settlement, "at_ms")?,
        ))
}
