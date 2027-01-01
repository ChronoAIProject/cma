//! Hand a late provider reply to the same sealed Key queue used by purge.
use super::*;
use crate::store::outbox_debts::{
    decode_sealed_credential_authority, DebtResource, ExpectedDebtGroup, ExpectedDebtGroups,
    Origin, OutboxDebtStore, WriterError,
};
use late_mint_rules::{
    late_mint_connection, late_mint_issuance, late_mint_reference, late_mint_sandbox_matches,
    late_mint_target_matches, payable_mint_next, LateMintIssuanceState, LateMintSandbox,
    MintConnection, MintReference, MintTarget, PayableMintAuthority, PayableMintNext,
};

const INLINE_REVOKE_GRACE_MS: i64 = 65_000;
const LATE_PROVIDER_KEY: &str = "late_provider_key_id";

/// The caller stages the returned key on the exact Unknown issuance in this
/// transaction. A refusal must abort that write with the debt handoff.
// formal: core — Check the exact staged BSON receipt, then follow the checked issuance, Sandbox, payable debt and connection decisions. | store::account_erasure::retirement_deferral::late_mint_rules::late_mint_issuance
pub(in crate::store) async fn schedule_late_mint_revocation(
    db: &Database,
    session: &mut ClientSession,
    issuance: &CredentialIssuance,
    retained_record: &Document,
    provider_key_id: &str,
    connection_ref: Option<&str>,
) -> Result<Option<String>, ApplyError> {
    let prepared = match &issuance.identity {
        IssuanceIdentity::Prepared {
            provider_identity,
            request_digest,
        } => Some((provider_identity.as_str(), request_digest.as_str())),
        IssuanceIdentity::LegacyUnobserved => None,
    };
    let state = match issuance.state {
        IssuanceState::Unknown => LateMintIssuanceState::Unknown,
        IssuanceState::Accepted => LateMintIssuanceState::Accepted,
    };
    let Some((provider_identity, request_digest)) = late_mint_issuance(state, prepared) else {
        return Ok(None);
    };
    if !staged_issuance_is_retained(
        db,
        session,
        issuance.sandbox_id.as_str(),
        retained_record,
        provider_key_id,
    )
    .await?
    {
        return Ok(None);
    }

    let Some(row) = majority_collection::<Document>(db, "sandboxes")
        .find_one(doc! {"_id": issuance.sandbox_id.as_str()})
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
    else {
        return Ok(None);
    };
    let sandbox = crate::store::sandboxes::read_sandbox(&row).map_err(ApplyError::Domain)?;
    let custody = LateMintSandbox {
        status: sandbox.status.as_str(),
        sandbox: sandbox.id.as_str(),
        owner: sandbox.owner.as_str(),
        managed: sandbox.credential.source.is_managed(),
        issuance_fence: row.get_i64("credential_issuance_fence").ok(),
    };
    if !late_mint_sandbox_matches(
        custody,
        issuance.sandbox_id.as_str(),
        issuance.owner.as_str(),
    ) {
        return Ok(None);
    }
    let Some(lease) = guards::retirement_lease(&row).map_err(|_| invalid("retirement lease"))?
    else {
        return Ok(None);
    };
    let seal = Seal::read(&row, &sandbox.id, &sandbox.owner, &lease)?;
    let origin = Origin {
        resource: DebtResource::Sandbox(sandbox.id.clone()),
        sandbox_id: sandbox.id.clone(),
        owner_id: sandbox.owner.clone(),
        op_id: seal.receipt.op_id.clone(),
        op_fence: seal.receipt.op_fence,
        write_fence: lease.op_fence,
    };
    let groups = row
        .get_document("retirement_expected_debt_groups")
        .map_err(|_| invalid("retirement debt groups"))?;
    let groups: ExpectedDebtGroups = bson::deserialize_from_document(groups.clone())
        .map_err(|_| invalid("retirement debt groups"))?;
    let mint = CredentialTarget::Mint {
        mint_op_id: issuance.operation_id.clone(),
        provider_identity: provider_identity.to_owned(),
        request_digest: request_digest.to_owned(),
    };
    let Some(sealed_connection) =
        payable_mint_connection(db, session, &origin, groups.credential, &mint).await?
    else {
        return Ok(None);
    };
    let MintConnection::Continue(connection) =
        late_mint_connection(sealed_connection.as_deref(), connection_ref)
    else {
        return Ok(None);
    };
    let Some(late) = LateKey::new(&sandbox, issuance, provider_key_id, None, connection)? else {
        return Ok(None);
    };
    schedule_supplement(
        db,
        session,
        &row,
        &sandbox,
        &seal,
        late,
        INLINE_REVOKE_GRACE_MS,
    )
    .await
}

// formal: blocked — Match the exact staged issuance and scalar provider key in the cause session. | MongoDB aggregation comparison | Match version, record and staged key by BSON type and value. | store::account_erasure::retirement_deferral::late_mint::tests::the_staged_mint_requires_the_exact_record_and_scalar_key
async fn staged_issuance_is_retained(
    db: &Database,
    session: &mut ClientSession,
    sandbox: &str,
    retained_record: &Document,
    provider_key_id: &str,
) -> Result<bool, ApplyError> {
    let staged_record = Bson::Document(retained_record.clone());
    let staged_key = Bson::from(provider_key_id);
    Ok(
        majority_collection::<Document>(db, sandbox_credentials::issuance::COLLECTION)
            .find_one(doc! {
                "_id": sandbox,
                "$expr": {"$and": [
                    guards::as_read("document_schema_version", Some(&Bson::Int64(1))),
                    guards::as_read("record", Some(&staged_record)),
                    guards::as_read(LATE_PROVIDER_KEY, Some(&staged_key)),
                ]},
            })
            .projection(doc! {"_id": 1})
            .session(session)
            .await
            .map_err(ApplyError::Driver)?
            .is_some(),
    )
}

#[cfg(test)]
#[path = "late_mint_mongo_tests.rs"]
mod tests;

/// A transferred Mint is payable on the linked successor in the same sealed
/// group. Canonical settlement validation checks its predecessor link.
// formal: core — Continue in sealed order through the checked kind, fence, payability and exact authority target. | store::account_erasure::retirement_deferral::late_mint_rules::payable_mint_next
async fn payable_mint_connection(
    db: &Database,
    session: &mut ClientSession,
    origin: &Origin,
    group: ExpectedDebtGroup,
    mint: &CredentialTarget,
) -> Result<Option<Option<String>>, ApplyError> {
    let ExpectedDebtGroup::Debts { debts } = group else {
        return Ok(None);
    };
    let CredentialTarget::Mint {
        mint_op_id,
        provider_identity,
        request_digest,
    } = mint
    else {
        return Err(invalid("sealed mint target"));
    };
    let expected = MintTarget {
        operation: mint_op_id,
        provider: provider_identity,
        request: request_digest,
    };
    let target = bson::serialize_to_document(mint).map_err(|_| invalid("sealed mint target"))?;
    let outbox = OutboxDebtStore::new(db);
    let rows = majority_collection::<Document>(db, OUTBOX_DEBTS);
    for reference in debts {
        let fence = match late_mint_reference(
            reference.kind == CompensationDebtKind::CredentialRevoke,
            reference.origin_fence,
        ) {
            MintReference::WrongKind => return Err(invalid("sealed credential debt kind")),
            MintReference::FenceOutOfRange => return Err(invalid("sealed mint fence")),
            MintReference::ReadDebt(fence) => fence,
        };
        let Some(row) = rows.find_one(doc! {
            "_id": &reference.key, "debt_key": &reference.key,
            "owner_id": origin.owner_id.as_str(), "sandbox_id": origin.sandbox_id.as_str(),
            "kind": CompensationDebtKind::CredentialRevoke.as_str(), "op_fence": fence,
            "status": {"$in": ["pending", "settled"]},
            "$or": [
                {"payload.targets": {"$elemMatch": &target}},
                {"payload.mint_op_id": mint_op_id, "payload.provider_identity": provider_identity,
                 "payload.request_digest": request_digest},
                {"payload.mint_op_id": mint_op_id, "prepared.provider_identity": provider_identity,
                 "prepared.request_digest": request_digest},
            ],
        }).session(&mut *session).await.map_err(ApplyError::Driver)? else {
            continue;
        };
        let payable = outbox
            .reference_payable_mint(session, &row, origin, mint)
            .await
            .map_err(debt_error)?;
        let next = match payable_mint_next(payable, None) {
            PayableMintNext::ReadAuthority => {
                let authority =
                    match decode_sealed_credential_authority(&row).map_err(debt_error)? {
                        None => PayableMintAuthority::Legacy,
                        Some(authority) => {
                            let matching = authority.targets.into_iter().find(|entry| {
                                let stored = match &entry.target {
                                    CredentialTarget::Mint {
                                        mint_op_id,
                                        provider_identity,
                                        request_digest,
                                    } => Some(MintTarget {
                                        operation: mint_op_id,
                                        provider: provider_identity,
                                        request: request_digest,
                                    }),
                                    _ => None,
                                };
                                late_mint_target_matches(stored, &expected)
                            });
                            match matching {
                                Some(entry) => PayableMintAuthority::Bound(entry.connection_ref),
                                None => PayableMintAuthority::MissingTarget,
                            }
                        }
                    };
                payable_mint_next(payable, Some(authority))
            }
            next => next,
        };
        match next {
            PayableMintNext::NextReference => {}
            PayableMintNext::Use(connection) => return Ok(Some(connection)),
            PayableMintNext::ReadAuthority | PayableMintNext::MissingTarget => {
                return Err(invalid("sealed mint authority target"))
            }
        }
    }
    Ok(None)
}

fn debt_error(error: WriterError) -> ApplyError {
    match error {
        WriterError::Mongo(error) => ApplyError::Driver(error),
        _ => invalid("sealed mint retirement authority"),
    }
}
