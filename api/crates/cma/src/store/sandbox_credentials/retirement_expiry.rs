//! The expiry witness is read from the exact accepted, managed custody row.

use super::*;
use crate::sandbox::{IssuanceIdentity, IssuanceState};
use crate::store::outbox_debts::{
    CredentialTarget, DebtCandidate, SealedCredentialIssuance, WriterError,
};
use cma_core_store::retired_credentials::identity::{
    retirement_material_projection, RetirementMaterial,
};
use layer2_core::sandbox::retirement_expiry_evidence::{
    retirement_expiry_evidence_matches, AcceptedExpiryIdentity, ExpiryIssuance,
    RetirementExpiryEvidence,
};
use layer2_core::seconds_from_rfc3339;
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
    let recorded = match &accepted.identity {
        IssuanceIdentity::Prepared {
            provider_identity,
            request_digest,
        } => Some(AcceptedExpiryIdentity {
            sandbox: accepted.sandbox_id.as_str(),
            owner: accepted.owner.as_str(),
            issuer: provider_identity,
            issuance: ExpiryIssuance {
                operation: &accepted.operation_id,
                digest: request_digest,
                generation: accepted.generation,
            },
        }),
        IssuanceIdentity::LegacyUnobserved => None,
    };
    if !retirement_expiry_evidence_matches(RetirementExpiryEvidence::Accepted {
        sealed: AcceptedExpiryIdentity {
            sandbox: sandbox.as_str(),
            owner: debt.owner_id.as_str(),
            issuer: provider_identity,
            issuance: ExpiryIssuance {
                operation: &sealed.mint_op_id,
                digest: &sealed.request_digest,
                generation: sealed.generation,
            },
        },
        is_accepted: accepted.state == IssuanceState::Accepted,
        recorded,
    }) {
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
    if !retirement_expiry_evidence_matches(RetirementExpiryEvidence::CreatedAt {
        accepted: &accepted.created_at,
        material: issued.as_ref().and_then(|value| value.as_str()),
    }) {
        return Ok(None);
    }
    let Ok(material) = mongodb::bson::deserialize_from_document::<RetirementMaterial>(row) else {
        return Ok(None);
    };
    if !retirement_expiry_evidence_matches(RetirementExpiryEvidence::Material {
        generation: sealed.generation,
        qualified_generation: material
            .qualify(&sandbox, &debt.owner_id, valid_provider_key_id)
            .ok(),
        key: provider_key_id,
        material_key: &material.provider_key_id,
        connection,
        material_connection: material
            .github_route
            .as_ref()
            .map(|route| route.service_id.as_str()),
    }) {
        return Ok(None);
    }
    Ok(layer2_core::sandbox::retirement_expiry_ceiling_ms(
        expiry
            .as_ref()
            .and_then(|value| seconds_from_rfc3339(value.as_str()?)),
        seconds_from_rfc3339(&accepted.created_at),
    ))
}
