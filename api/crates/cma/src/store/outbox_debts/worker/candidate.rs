//! Parse one stored debt row into its dispatch candidate.

use super::*;
use crate::store::outbox_debts::reauthorization::{decode_admission, sealed_grant};

pub(super) fn candidate(row: &Document) -> Result<DebtCandidate, WriterError> {
    let kind = kind(row)?;
    let stored_claim = row.get("claim").cloned();
    let stored_claim_revision = row.get("claim_revision").cloned();
    let claim = ClaimMetadata::read(row);
    let identity = verify_stored_identity(row).and_then(|()| super::settlement::native_origin(row));
    let (payload, origin) = match identity {
        Ok(origin) if claim.valid => (
            decode_payload(row, kind, origin.as_ref())
                .unwrap_or(DebtPayload::Invalid(AttemptError::InvalidPayload)),
            origin,
        ),
        _ => (DebtPayload::Invalid(AttemptError::InvalidEnvelope), None),
    };
    let (payload, reauthorization_admission) = match decode_admission(row) {
        Ok(admission) => (payload, admission),
        Err(_) => (DebtPayload::Invalid(AttemptError::InvalidEnvelope), None),
    };
    Ok(DebtCandidate {
        debt_key: row
            .get_str("_id")
            .map_err(|_| WriterError::Invalid("stored debt key"))?
            .to_owned(),
        sandbox_id: row
            .get_str("sandbox_id")
            .map_err(|_| WriterError::Invalid("stored Sandbox id"))?
            .to_owned(),
        kind,
        owner_id: SubjectId::new(
            row.get_str("owner_id")
                .map_err(|_| WriterError::Invalid("stored owner id"))?,
        ),
        origin,
        payload,
        reauthorization_parked: row.get_str("last_error").ok()
            == Some(AttemptError::ReauthorizationRequired.as_str()),
        reauthorization_admission,
        sealed_grant: sealed_grant(row),
        credential_issuance_authority: decode_sealed_credential_authority(row).ok().flatten(),
        origin_fence: fence(row).ok(),
        stored_origin_fence: row.get("op_fence").cloned(),
        stored_claim,
        stored_claim_revision,
        stored_effect: EFFECT_FIELDS
            .iter()
            .filter_map(|field| {
                row.get(field)
                    .map(|value| (field.to_string(), value.clone()))
            })
            .collect(),
        shard_id: u16::try_from(integer(row, "shard_id")?)
            .map_err(|_| WriterError::Invalid("stored shard"))?,
        attempts: stored_attempts(row)?,
        claim_revision: claim.revision,
        mint_quiescence_anchor_ms: match (
            optional_integer(row, "pending_activated_at_ms")
                .ok()
                .flatten(),
            optional_integer(row, "mint_dispatched_at_ms")
                .ok()
                .flatten(),
        ) {
            (Some(activated), Some(dispatched)) => Some(activated.max(dispatched)),
            (Some(activated), None) => Some(activated),
            (None, Some(dispatched)) => Some(dispatched),
            (None, None) => None,
        },
        next_attempt_at_ms: integer(row, "next_attempt_at_ms")?,
    })
}
