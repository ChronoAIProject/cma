//! Definitions that move to `cma-sandbox-ops`.

use super::*;

pub(in crate::store) const SUPPLEMENT: &str = "retirement_credential_supplement";

pub(in super::super) fn supplemental_key(
    sandbox_id: &str,
    owner_id: &str,
    op_id: &str,
    fence: i64,
    identity: &Document,
) -> Result<String, ApplyError> {
    layer2_core::profiles::content_digest(&(
        "retirement-credential-supplement-v1",
        sandbox_id,
        owner_id,
        op_id,
        fence,
        identity,
    ))
    .map_err(|_| invalid("supplemental retirement credential identity"))
}

/// Validate the deterministic envelope before treating it as an ordinary
/// credential effect. The caller also verifies the parent seal while claiming
/// or settling the debt.
pub(in crate::store) fn supplemental_debt_key(
    row: &Document,
) -> Result<Option<String>, WriterError> {
    if !row.contains_key(SUPPLEMENT) {
        return Ok(None);
    }
    let invalid = |_| WriterError::Invalid("supplemental retirement credential identity");
    let identity = row.get_document(SUPPLEMENT).map_err(invalid)?;
    let sandbox = row.get_str("sandbox_id").map_err(invalid)?;
    let owner = row.get_str("owner_id").map_err(invalid)?;
    let op_id = row.get_str("op_id").map_err(invalid)?;
    let fence = row.get_i64("op_fence").map_err(invalid)?;
    let target = CredentialTarget::Key {
        provider_identity: identity
            .get_str("provider_identity")
            .map_err(invalid)?
            .to_owned(),
        provider_key_id: identity
            .get_str("provider_key_id")
            .map_err(invalid)?
            .to_owned(),
    };
    let target_bson = bson::serialize_to_bson(&target)
        .map_err(|_| WriterError::Invalid("supplemental retirement credential target"))?;
    let generation = identity.get_i64("generation").map_err(invalid)?;
    let authority: SealedCredentialAuthority =
        bson::deserialize_from_document(row.get_document(AUTHORITY).map_err(invalid)?.clone())
            .map_err(|_| WriterError::Invalid("supplemental retirement credential authority"))?;
    // The general decoder verifies the debt key through this function.
    authority.validate(
        &SubjectId::new(owner),
        &SandboxId(sandbox.to_owned()),
        &[target],
    )?;
    let captured_generation = authority.targets[0]
        .issuance
        .as_ref()
        .and_then(|issuance| i64::try_from(issuance.generation).ok());
    let shard = row
        .get_i64("shard_id")
        .or_else(|_| row.get_i32("shard_id").map(i64::from))
        .map_err(invalid)?;
    if identity.len() != 3
        || generation <= 0
        || captured_generation != Some(generation)
        || shard != i64::from(layer2_core::sandbox_shard_id(sandbox))
        || fence <= 0
        || row.get_str("resource_kind").ok() != Some("sandbox")
        || row.get_str("resource_id").ok() != Some(sandbox)
        || row.get_str("kind").ok() != Some(CompensationDebtKind::CredentialRevoke.as_str())
        || row.get("source_guard") != Some(&Bson::Null)
        || row.get_document("payload").ok() != Some(&doc! {"targets": [target_bson]})
    {
        return Err(WriterError::Invalid(
            "supplemental retirement credential identity",
        ));
    }
    let key = supplemental_key(sandbox, owner, op_id, fence, identity)
        .map_err(|_| WriterError::Invalid("supplemental retirement credential identity"))?;
    if row.get_str("_id").ok() != Some(&key) || row.get_str("debt_key").ok() != Some(&key) {
        return Err(WriterError::Invalid(
            "supplemental retirement credential key",
        ));
    }
    Ok(Some(key))
}
