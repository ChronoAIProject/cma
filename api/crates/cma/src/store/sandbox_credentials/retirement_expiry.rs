//! The expiry witness is read from the exact accepted, managed custody row.

use super::retirement_identity::{retirement_material_projection, RetirementMaterial};
use super::*;
use crate::sandbox::{IssuanceIdentity, IssuanceState};
use crate::store::outbox_debts::{
    CredentialTarget, DebtCandidate, SealedCredentialIssuance, WriterError,
};
use mongodb::{ClientSession, Database};

/// Return the next whole second as a conservative bound. The managed
/// credential writer truncates the issuer's absolute expiry to seconds.
// formal: blocked — Qualify the accepted issuance and read the material from MongoDB before releasing its custody. | retirement_expiry_settles_retrying_debt_at_sixty_six_minutes
pub(in crate::store) async fn retired_key_expiry(
    session: &mut ClientSession,
    database: &Database,
    debt: &DebtCandidate,
    target: &CredentialTarget,
    sealed: &SealedCredentialIssuance,
    connection: Option<&str>,
) -> Result<Option<i64>, WriterError> {
    let CredentialTarget::Key {
        provider_identity,
        provider_key_id,
    } = target
    else {
        return Ok(None);
    };
    let sandbox = SandboxId(debt.sandbox_id.clone());
    let issuance = database
        .collection::<Document>(issuance::COLLECTION)
        .find_one(doc! {"_id": sandbox.as_str()})
        .session(&mut *session)
        .await?;
    let Some(accepted) = issuance.and_then(|row| issuance_record::decode(row).ok()) else {
        return Ok(None);
    };
    if accepted.state != IssuanceState::Accepted
        || accepted.sandbox_id != sandbox
        || accepted.owner != debt.owner_id
        || accepted.generation != sealed.generation
        || accepted.operation_id != sealed.mint_op_id
        || !matches!(&accepted.identity, IssuanceIdentity::Prepared {
            provider_identity: issuer, request_digest,
        } if issuer == provider_identity && request_digest == &sealed.request_digest)
    {
        return Ok(None);
    }
    let mut projection = retirement_material_projection();
    projection.extend(doc! {"expires_at": 1, "issued_at": 1});
    let row = database
        .collection::<Document>(SANDBOX_CREDENTIALS)
        .find_one(doc! {"_id": credential_id(&sandbox, sealed.generation)})
        .projection(projection)
        .session(&mut *session)
        .await?;
    let Some(mut row) = row else { return Ok(None) };
    let expiry = row.remove("expires_at");
    let issued = row.remove("issued_at");
    if issued.as_ref().and_then(|value| value.as_str()) != Some(accepted.created_at.as_str()) {
        return Ok(None);
    }
    let Ok(material) = mongodb::bson::deserialize_from_document::<RetirementMaterial>(row) else {
        return Ok(None);
    };
    if material.qualify(&sandbox, &debt.owner_id).ok() != Some(sealed.generation)
        || &material.provider_key_id != provider_key_id
        || !material.matches_connection(connection)
    {
        return Ok(None);
    }
    Ok(expiry
        .as_ref()
        .and_then(|value| seconds_from_rfc3339(value.as_str()?))
        .zip(seconds_from_rfc3339(&accepted.created_at))
        .filter(|&(expiry, issued)| expiry > issued)
        .and_then(|(seconds, _)| {
            i64::try_from(seconds)
                .ok()?
                .checked_add(1)?
                .checked_mul(1_000)
        }))
}
