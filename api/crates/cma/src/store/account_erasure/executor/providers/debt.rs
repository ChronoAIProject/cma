//! Retained credential identities in native and migrated outbox debts.

use super::{Bson, Document, ErasureBlock, ErasureFailure, Retained};
use crate::store::account_erasure::provider_debt_rules::{
    debt_field, debt_identity, debt_route, migrated_credential, native_payload, native_targets,
    DebtField, DebtRoute, DebtTarget, MigratedCredential, NativePayload,
};
use crate::store::outbox_debts::{
    decode_migrated_credential, verify_stored_identity, CredentialTarget, DebtPayload,
};

// formal: no decision — Construct the retained outbox corruption verdict.
pub(super) fn corrupt_debt() -> ErasureFailure {
    ErasureFailure::Blocked {
        reason: ErasureBlock::CorruptRecord {
            collection: cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS.into(),
        },
    }
}

// formal: core — Use the stored debt shape to read the appropriate credential evidence. | BSON and outbox decoders | Read the exact kind and envelope fields before choosing native or migrated evidence. | store::account_erasure::provider_debt_rules::debt_route
pub(super) fn collect_debt_targets(
    debt: &Document,
    retained: &mut Retained,
) -> Result<(), ErasureFailure> {
    let kind = debt.get_str("kind").map_err(|_| corrupt_debt())?;
    match debt_route(
        kind,
        debt.contains_key("resource_kind"),
        debt.contains_key("resource_id"),
        debt.contains_key("op_id"),
    ) {
        DebtRoute::MigratedCredential => collect_migrated_credentials(debt, retained)?,
        DebtRoute::VerifyMigratedIdentity => {
            verify_stored_identity(debt).map_err(|_| corrupt_debt())?;
        }
        DebtRoute::NativeCredential => {
            let payload = debt.get_document("payload").map_err(|_| corrupt_debt())?;
            if let NativePayload::Targets =
                native_payload(payload.len(), payload.contains_key("mint_op_id"))
            {
                collect_native_targets(payload, retained)?;
                // The typed payload was already read. Captured issuance records can retain
                // additional identities in the rest of the debt.
                return debt
                    .iter()
                    .filter(|(field, _)| *field != "payload")
                    .try_for_each(|(field, value)| collect_target_value(field, value, retained));
            }
        }
        DebtRoute::WalkNative => {}
    }
    collect_document_targets(debt, retained)
}

// formal: core — Retain the full native target prefix and refuse an empty or corrupt array. | BSON credential target decoder | Pass every decoded target to the checked prefix read before visiting captured debt evidence. | store::account_erasure::provider_debt_rules::native_targets
fn collect_native_targets(
    payload: &Document,
    retained: &mut Retained,
) -> Result<(), ErasureFailure> {
    let raw = payload.get("targets").ok_or_else(corrupt_debt)?;
    let targets: Vec<CredentialTarget> =
        mongodb::bson::deserialize_from_bson(raw.clone()).map_err(|_| corrupt_debt())?;
    let observed: Vec<_> = targets
        .iter()
        .map(|target| match target {
            CredentialTarget::Mint { mint_op_id, .. } => {
                checked_identity(mint_op_id).map(DebtTarget::Mint)
            }
            CredentialTarget::Key {
                provider_key_id, ..
            } => checked_identity(provider_key_id).map(DebtTarget::Key),
        })
        .collect();
    let selected = native_targets(&observed);
    for target in selected.prefix {
        match target {
            DebtTarget::Mint(id) => {
                retained.operations.insert(id.to_owned());
            }
            DebtTarget::Key(id) => {
                retained.keys.insert(id.to_owned());
            }
        }
    }
    if selected.complete {
        Ok(())
    } else {
        Err(corrupt_debt())
    }
}

// formal: core — Keep the decoded migrated Mint, keys and unobserved evidence. | Migrated outbox decoder | Reject a Key in the Mint slot, retain the identities in their decoded order and raise missing proof after a clean read. | store::account_erasure::provider_debt_rules::migrated_credential
fn collect_migrated_credentials(
    debt: &Document,
    retained: &mut Retained,
) -> Result<(), ErasureFailure> {
    let DebtPayload::MigratedCredential {
        mint,
        key_ids,
        unobserved,
    } = decode_migrated_credential(debt).map_err(|_| corrupt_debt())?
    else {
        return Err(corrupt_debt());
    };
    let observed = mint.as_ref().map(|target| match target {
        CredentialTarget::Mint { mint_op_id, .. } => DebtTarget::Mint(mint_op_id),
        CredentialTarget::Key {
            provider_key_id, ..
        } => DebtTarget::Key(provider_key_id),
    });
    let MigratedCredential::Continue {
        mint,
        missing_proof,
    } = migrated_credential(observed, retained.missing_proof, unobserved)
    else {
        return Err(corrupt_debt());
    };
    if let Some(mint) = mint {
        retained
            .operations
            .insert(checked_identity(mint).ok_or_else(corrupt_debt)?.to_owned());
    }
    for key in key_ids {
        retained
            .keys
            .insert(checked_identity(&key).ok_or_else(corrupt_debt)?.to_owned());
    }
    retained.missing_proof = missing_proof;
    Ok(())
}

// formal: core — Accept the original identifier only with non-whitespace text and no control characters. | Rust Unicode predicates | Send the actual text and its two existing Unicode observations to the checked decision. | store::account_erasure::provider_debt_rules::debt_identity
fn checked_identity(id: &str) -> Option<&str> {
    debt_identity(id, !id.trim().is_empty(), id.chars().any(char::is_control))
}

// formal: core — Keep the exact nested Mint or provider key field. | BSON string lookup | Refuse a named field with a non-string value and descend only through other fields. | store::account_erasure::provider_debt_rules::debt_field
fn collect_target_value(
    field: &str,
    value: &Bson,
    retained: &mut Retained,
) -> Result<(), ErasureFailure> {
    let (identities, id) = match debt_field(field, value.as_str()) {
        DebtField::Target(DebtTarget::Mint(id)) => (&mut retained.operations, id),
        DebtField::Target(DebtTarget::Key(id)) => (&mut retained.keys, id),
        DebtField::Invalid => return Err(corrupt_debt()),
        DebtField::Descend => return collect_nested_targets(value, retained),
    };
    identities.insert(checked_identity(id).ok_or_else(corrupt_debt)?.to_owned());
    Ok(())
}

// formal: core — Visit every field of the decoded document. | BSON document order | Carry the original names and values to the checked field decision and stop at its first refusal. | store::account_erasure::provider_debt_rules::debt_field
fn collect_document_targets(
    document: &Document,
    retained: &mut Retained,
) -> Result<(), ErasureFailure> {
    document
        .iter()
        .try_for_each(|(field, value)| collect_target_value(field, value, retained))
}

// formal: core — Visit nested documents and arrays in their retained order. | BSON containers | Forward each original document field to the checked field decision and propagate its first refusal. | store::account_erasure::provider_debt_rules::debt_field
fn collect_nested_targets(value: &Bson, retained: &mut Retained) -> Result<(), ErasureFailure> {
    match value {
        Bson::Document(document) => collect_document_targets(document, retained),
        Bson::Array(items) => items
            .iter()
            .try_for_each(|item| collect_nested_targets(item, retained)),
        _ => Ok(()),
    }
}
