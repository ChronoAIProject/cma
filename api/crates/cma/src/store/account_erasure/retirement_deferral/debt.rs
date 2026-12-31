use super::*;
use crate::store::outbox_debts::{
    validate_sealed_credential_authority, OutboxDebtStore, SealedCredentialAuthority, WriterError,
};
use cma_account::retirement_policy::{
    plan_supplement_settlement, supplemental_debt_envelope_valid, supplemental_debt_keys_valid,
    SupplementSettlement, SupplementalDebtEnvelope,
};
use layer2_core::{SandboxId, SubjectId};
use std::collections::BTreeSet;

pub(in crate::store) use cma_sandbox_ops::outbox_candidate::RETIREMENT_CREDENTIAL_SUPPLEMENT as SUPPLEMENT;

pub(super) fn supplemental_key(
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
    validate_sealed_credential_authority(
        &authority,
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
    if !supplemental_debt_envelope_valid(SupplementalDebtEnvelope {
        identity_fields: identity.len(),
        generation,
        captured_generation,
        shard,
        expected_shard: i64::from(layer2_core::sandbox_shard_id(sandbox)),
        fence,
        resource_kind: row.get_str("resource_kind").ok(),
        resource_id: row.get_str("resource_id").ok(),
        sandbox,
        kind: row.get_str("kind").ok(),
        credential_kind: CompensationDebtKind::CredentialRevoke.as_str(),
        null_source_guard: row.get("source_guard") == Some(&Bson::Null),
        exact_target: row.get_document("payload").ok() == Some(&doc! {"targets": [target_bson]}),
    }) {
        return Err(WriterError::Invalid(
            "supplemental retirement credential identity",
        ));
    }
    let key = supplemental_key(sandbox, owner, op_id, fence, identity)
        .map_err(|_| WriterError::Invalid("supplemental retirement credential identity"))?;
    if !supplemental_debt_keys_valid(row.get_str("_id").ok(), row.get_str("debt_key").ok(), &key) {
        return Err(WriterError::Invalid(
            "supplemental retirement credential key",
        ));
    }
    Ok(Some(key))
}

pub(super) async fn supplements_are_settled(
    db: &Database,
    session: &mut ClientSession,
    seal: &Seal,
    keys: &Bson,
) -> Result<bool, ApplyError> {
    let keys = keys
        .as_array()
        .ok_or_else(|| invalid("supplemental retirement credential keys"))?;
    let mut outstanding = keys
        .iter()
        .map(Bson::as_str)
        .collect::<Option<BTreeSet<_>>>()
        .ok_or_else(|| invalid("supplemental retirement credential key"))?;
    if outstanding.len() != keys.len() {
        return Err(invalid("duplicate supplemental retirement credentials"));
    }
    let receipt = &seal.receipt;
    let fence = i64::try_from(receipt.op_fence).map_err(|_| invalid("retirement seal fence"))?;
    let debts = majority_collection::<Document>(db, OUTBOX_DEBTS);
    let outbox = OutboxDebtStore::new(db);
    let mut rows = debts
        .find(doc! {
            "_id": {"$in": keys},
            "sandbox_id": receipt.sandbox_id.as_str(), "owner_id": receipt.owner.as_str(),
            "op_id": &receipt.op_id, "op_fence": fence,
            "status": "settled",
        })
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    while let Some(row) = rows
        .next(session)
        .await
        .transpose()
        .map_err(ApplyError::Driver)?
    {
        let Some(key) = supplemental_debt_key(&row)
            .map_err(|_| invalid("supplemental retirement credential identity"))?
        else {
            return Ok(false);
        };
        let valid_receipt = outbox
            .reference_settled(session, &row, None)
            .await
            .map_err(|error| match error {
                WriterError::Mongo(error) => ApplyError::Driver(error),
                _ => invalid("supplemental retirement credential settlement"),
            })?;
        let SupplementSettlement::Consume(settled) = plan_supplement_settlement(valid_receipt, key)
        else {
            return Ok(false);
        };
        if !outstanding.remove(settled.as_str()) {
            return Ok(false);
        }
    }
    Ok(outstanding.is_empty())
}
