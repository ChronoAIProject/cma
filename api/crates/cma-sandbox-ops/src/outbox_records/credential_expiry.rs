//! Validate that expiry evidence covers the entire sealed credential debt.

use super::credential_seal::decode_sealed_credential_authority;
use super::fields::{decode, integer, optional_document};
use super::late_mint_watch::LATE_MINT_WATCH_FIELD;
use super::stored_identity::RowChecks;
use cma_core_store::outbox_debt_storage::{
    SealedCredentialIssuance, SealedCredentialTargetAuthority, WriterError,
};
use cma_sandbox_domain::{
    key_expiry::key_expired_for_retirement,
    retirement_expiry_evidence::{
        covered_expiry_key, retirement_expiry_evidence_matches, ExpiryIssuance, ExpiryTarget,
        RetirementExpiryEvidence, SealedExpiryTarget,
    },
};

use crate::outbox_debt_claim::SealedCredentialAuthority;
use crate::outbox_shared_values::CredentialTarget;
use bson::Document;
use layer2_core::sandbox::RetirementAuthorityVersion;
use serde::{Deserialize, Serialize};

pub const RECEIPT: &str = "credential_expiry";
pub const EVIDENCE_PREFIX: &str = "credential-expiry:";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpiryReceipt {
    #[cfg_attr(verus_keep_ghost, serde(with = "ExpiryKeySerde"))]
    pub key: CredentialTarget,
    #[cfg_attr(verus_keep_ghost, serde(with = "ExpiryIssuanceSerde"))]
    pub issuance: SealedCredentialIssuance,
    pub expiry_upper_bound_ms: i64,
    pub observed_at_ms: i64,
}

// The proof build uses the same tags and fields through Serde's remote derive.
#[cfg(verus_keep_ghost)]
#[derive(Serialize, Deserialize)]
#[serde(
    remote = "CredentialTarget",
    tag = "kind",
    rename_all = "snake_case",
    deny_unknown_fields
)]
enum ExpiryKeySerde {
    Mint {
        mint_op_id: String,
        provider_identity: String,
        request_digest: String,
    },
    Key {
        provider_identity: String,
        provider_key_id: String,
    },
}

#[cfg(verus_keep_ghost)]
#[derive(Serialize, Deserialize)]
#[serde(remote = "SealedCredentialIssuance", deny_unknown_fields)]
struct ExpiryIssuanceSerde {
    mint_op_id: String,
    request_digest: String,
    generation: u64,
}

// formal: no decision — Borrow the fields of the decoded credential target without changing its variant.
fn expiry_target(target: &CredentialTarget) -> ExpiryTarget<'_> {
    match target {
        CredentialTarget::Key {
            provider_identity,
            provider_key_id,
        } => ExpiryTarget::Key {
            issuer: provider_identity,
            id: provider_key_id,
        },
        CredentialTarget::Mint {
            provider_identity,
            mint_op_id,
            request_digest,
        } => ExpiryTarget::Mint {
            issuer: provider_identity,
            operation: mint_op_id,
            digest: request_digest,
        },
    }
}

// formal: no decision — Borrow the original sealed issuance fields.
fn expiry_issuance(issuance: &SealedCredentialIssuance) -> ExpiryIssuance<'_> {
    ExpiryIssuance {
        operation: &issuance.mint_op_id,
        digest: &issuance.request_digest,
        generation: issuance.generation,
    }
}

/// The accepted issuance journal records one key. Borrow that key and its
/// issuance only after the exact decoded target list qualifies.
// formal: blocked — Select the original entry at the index given by the domain rule. | BSON boundary | The decoded sealed roster is outside the proof. | outbox_settlement_proof::expiry_requires_the_exact_sealed_key_and_elapsed_window
pub fn covered_key(
    authority: &SealedCredentialAuthority,
) -> Option<(&SealedCredentialTargetAuthority<RetirementAuthorityVersion>, &SealedCredentialIssuance)> {
    let targets: Vec<_> = authority
        .targets
        .iter()
        .map(|entry| SealedExpiryTarget {
            target: expiry_target(&entry.target),
            issuance: entry.issuance.as_ref().map(expiry_issuance),
        })
        .collect();
    let index = covered_expiry_key(&targets)?;
    let key = &authority.targets[index];
    Some((key, key.issuance.as_ref()?))
}

// formal: blocked — Decode and match the exact settlement and sealed debt before applying the domain rule. | outbox_settlement_proof::expiry_requires_the_exact_sealed_key_and_elapsed_window
pub(super) fn valid_receipt(
    row: &Document,
    settlement: &Document,
    checks: RowChecks,
) -> Result<bool, WriterError> {
    let Some(authority) = decode_sealed_credential_authority(row, checks)? else {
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
        && retirement_expiry_evidence_matches(RetirementExpiryEvidence::Receipt {
            key: expiry_target(&key.target),
            issuance: expiry_issuance(issuance),
            receipt_key: expiry_target(&receipt.key),
            receipt_issuance: expiry_issuance(&receipt.issuance),
            bound_ms: receipt.expiry_upper_bound_ms,
        })
        && key_expired_for_retirement(
            Some(receipt.expiry_upper_bound_ms),
            receipt.observed_at_ms,
            integer(settlement, "at_ms")?,
        ))
}
