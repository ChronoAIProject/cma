//! Validate that expiry evidence covers the entire sealed credential debt.

use super::*;
use layer2_core::sandbox::{
    key_expired_for_retirement,
    retirement_expiry_evidence::{
        covered_expiry_key, covered_retirement_key, retirement_expiry_evidence_matches,
        ExpiryIssuance, ExpiryTarget, RetirementExpiryEvidence, SealedExpiryTarget,
    },
};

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

// formal: no decision — Borrow every target and its associated issuance in their original order.
fn sealed_targets(authority: &SealedCredentialAuthority) -> Vec<SealedExpiryTarget<'_>> {
    authority
        .targets
        .iter()
        .map(|entry| SealedExpiryTarget {
            target: expiry_target(&entry.target),
            issuance: entry.issuance.as_ref().map(expiry_issuance),
        })
        .collect()
}

/// The accepted issuance journal records one key. Borrow that key and its
/// issuance only after the exact decoded target list qualifies.
// formal: core — Borrow each decoded target, then select the original entry at the checked index. | covered_expiry_key_rule
pub(super) fn covered_key(
    authority: &SealedCredentialAuthority,
) -> Option<(&SealedCredentialTargetAuthority, &SealedCredentialIssuance)> {
    let index = covered_expiry_key(&sealed_targets(authority))?;
    let key = &authority.targets[index];
    Some((key, key.issuance.as_ref()?))
}

impl SealedCredentialAuthority {
    // formal: blocked — Select the only covered key for retirement. | cross-crate call | cma-sandbox-domain proves covered_retirement_key_rule. CMA passes the debt kind and sandbox checks, seal validation result and sealed targets. | composition::outbox::retirement_tests::readmission::sealed_debt_rechecks_the_claim_after_delete
    pub(crate) fn retirement_key<'a>(
        &'a self,
        row: &DebtCandidate,
        targets: &[CredentialTarget],
    ) -> Option<(&'a str, &'a str)> {
        let index = covered_retirement_key(
            row.kind == CREDENTIAL,
            self.sandbox_id.as_str() == row.sandbox_id,
            self.validate(&row.owner_id, &self.sandbox_id, targets)
                .is_ok(),
            &sealed_targets(self),
        )?;
        let entry = &self.targets[index];
        match &entry.target {
            CredentialTarget::Key {
                provider_identity,
                provider_key_id,
            } => Some((provider_identity, provider_key_id)),
            CredentialTarget::Mint { .. } => None,
        }
    }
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
