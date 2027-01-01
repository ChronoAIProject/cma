//! The sealed authority under which the credentials of a debt were issued.

use bson::Document;
use cma_core_store::outbox_debt_storage::{SealedCredentialIssuance, WriterError};
use cma_core_store::rules::lower_hex_64;
use cma_types::{CompensationDebtKind, SandboxId, SubjectId};

use super::row_state::decode_payload;
use super::stored_identity::{verify_stored_identity, RowChecks};
use super::{native_origin, DebtPayload};
use crate::outbox_candidate::CREDENTIAL_ISSUANCE_AUTHORITY;
use crate::outbox_debt_claim::SealedCredentialAuthority;
use crate::outbox_settlement_rules::{
    sealed_credential_entry, sealed_credential_roster, sealed_issuance_provider,
    SealedIssuanceTarget,
};
use crate::outbox_shared_values::CredentialTarget;

const CREDENTIAL: CompensationDebtKind = CompensationDebtKind::CredentialRevoke;

// formal: no decision — Name the one refusal of a damaged authority.
fn invalid() -> WriterError {
    WriterError::Invalid("sealed credential issuance authority")
}

// formal: core — Bind exact owner, Sandbox and target roster before applying the proved sealed connection and issuance rules. | outbox_settlement_rules::sealed_credential_roster
pub fn validate_sealed_credential_authority(
    authority: &SealedCredentialAuthority,
    owner: &SubjectId,
    sandbox: &SandboxId,
    targets: &[CredentialTarget],
    mint_name: fn(&str) -> bool,
) -> Result<(), WriterError> {
    if !sealed_credential_roster(
        authority.owner_id.as_str(),
        owner.as_str(),
        authority.sandbox_id.as_str(),
        sandbox.as_str(),
        authority
            .targets
            .iter()
            .map(|entry| entry.target.clone())
            .collect(),
        targets.to_vec(),
    ) {
        return Err(invalid());
    }
    for entry in &authority.targets {
        if !sealed_credential_entry(
            entry.connection_ref.as_deref(),
            entry.original_grant.map(|grant| grant.granted_at_ms),
            entry.issuance.is_some(),
        ) {
            return Err(invalid());
        }
        if let Some(issuance) = &entry.issuance {
            validate_sealed_credential_issuance(issuance, &entry.target, mint_name)?;
        }
    }
    Ok(())
}

// formal: core — Check exact issuance identity and signed generation before the form of the mint and of both digests. | outbox_settlement_rules::sealed_issuance_provider | cma_core_store::rules::lower_hex_64
fn validate_sealed_credential_issuance(
    issuance: &SealedCredentialIssuance,
    target: &CredentialTarget,
    mint_name: fn(&str) -> bool,
) -> Result<(), WriterError> {
    let target = match target {
        CredentialTarget::Key {
            provider_identity, ..
        } => SealedIssuanceTarget::Key(provider_identity),
        CredentialTarget::Mint {
            mint_op_id,
            provider_identity,
            request_digest,
        } => SealedIssuanceTarget::Mint {
            operation: mint_op_id,
            provider: provider_identity,
            digest: request_digest,
        },
    };
    let provider_identity = sealed_issuance_provider(
        target,
        &issuance.mint_op_id,
        &issuance.request_digest,
        issuance.generation,
    )
    .ok_or_else(invalid)?;
    if !mint_name(&issuance.mint_op_id)
        || !lower_hex_64(provider_identity.as_bytes())
        || !lower_hex_64(issuance.request_digest.as_bytes())
    {
        return Err(invalid());
    }
    Ok(())
}

/// Read the authority of a credential debt together with the identity and the targets it was sealed for.
// formal: blocked — Verify the row, its origin and its payload, then compare the sealed roster through outbox_settlement_rules::sealed_credential_roster. | BSON boundary | The stored document is outside the proof. | outbox_debt_row::a_sealed_authority_belongs_to_its_own_row
pub fn decode_sealed_credential_authority(
    row: &Document,
    checks: RowChecks,
) -> Result<Option<SealedCredentialAuthority>, WriterError> {
    let Some(raw) = row.get(CREDENTIAL_ISSUANCE_AUTHORITY) else {
        return Ok(None);
    };
    let lineage: SealedCredentialAuthority =
        bson::deserialize_from_bson(raw.clone()).map_err(|_| invalid())?;
    verify_stored_identity(row, checks).map_err(|_| invalid())?;
    let origin = native_origin(row)
        .map_err(|_| invalid())?
        .ok_or_else(invalid)?;
    if row.get_str("kind").ok() != Some(CREDENTIAL.as_str()) {
        return Err(invalid());
    }
    let DebtPayload::Credentials(targets) =
        decode_payload(row, CREDENTIAL, Some(&origin)).map_err(|_| invalid())?
    else {
        return Err(invalid());
    };
    let raw_targets = row
        .get_document("payload")
        .and_then(|payload| payload.get_array("targets"))
        .map_err(|_| invalid())?;
    if raw_targets.len() != targets.len() {
        return Err(invalid());
    }
    validate_sealed_credential_authority(
        &lineage,
        &origin.owner_id,
        &origin.sandbox_id,
        &targets,
        checks.mint_name,
    )?;
    Ok(Some(lineage))
}
