//! Hand a late provider reply to the same sealed Key queue used by purge.
use super::*;
use crate::store::outbox_debts::{
    decode_sealed_credential_authority, DebtResource, ExpectedDebtGroup, ExpectedDebtGroups,
    Origin, OutboxDebtStore, WriterError,
};

const INLINE_REVOKE_GRACE_MS: i64 = 65_000;
const LATE_PROVIDER_KEY: &str = "late_provider_key_id";

/// The caller stages the returned key on the exact Unknown issuance in this
/// transaction. A refusal must abort that write with the debt handoff.
pub(in crate::store) async fn schedule_late_mint_revocation(
    db: &Database,
    session: &mut ClientSession,
    issuance: &CredentialIssuance,
    provider_key_id: &str,
    connection_ref: Option<&str>,
) -> Result<Option<String>, ApplyError> {
    let IssuanceIdentity::Prepared {
        provider_identity,
        request_digest,
    } = &issuance.identity
    else {
        return Ok(None);
    };
    if issuance.state != IssuanceState::Unknown {
        return Ok(None);
    }
    let Some(staged) =
        majority_collection::<Document>(db, sandbox_credentials::issuance::COLLECTION)
            .find_one(
                doc! {"_id": issuance.sandbox_id.as_str(), LATE_PROVIDER_KEY: provider_key_id},
            )
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
    else {
        return Ok(None);
    };
    if sandbox_credentials::decode_issuance_record(staged)
        .ok()
        .as_ref()
        != Some(issuance)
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
    if !matches!(
        sandbox.status,
        SandboxStatus::Retiring | SandboxStatus::Retired
    ) || sandbox.owner != issuance.owner
        || sandbox.id != issuance.sandbox_id
        || !sandbox.credential.source.is_managed()
        || !row
            .get_i64("credential_issuance_fence")
            .is_ok_and(|fence| fence > 0)
    {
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
        provider_identity: provider_identity.clone(),
        request_digest: request_digest.clone(),
    };
    let Some(sealed_connection) =
        payable_mint_connection(db, session, &origin, groups.credential, &mint).await?
    else {
        return Ok(None);
    };
    if sealed_connection
        .as_deref()
        .zip(connection_ref)
        .is_some_and(|(sealed, supplied)| sealed != supplied)
    {
        return Ok(None);
    }
    let Some(late) = LateKey::new(
        &sandbox,
        issuance,
        provider_key_id,
        sandbox.credential.source.is_managed(),
        None,
        sealed_connection.as_deref().or(connection_ref),
    )?
    else {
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

/// A transferred Mint is payable on the linked successor in the same sealed
/// group. Canonical settlement validation checks its predecessor link.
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
    let target = bson::serialize_to_document(mint).map_err(|_| invalid("sealed mint target"))?;
    let outbox = OutboxDebtStore::new(db);
    let rows = majority_collection::<Document>(db, OUTBOX_DEBTS);
    for reference in debts {
        if reference.kind != CompensationDebtKind::CredentialRevoke {
            return Err(invalid("sealed credential debt kind"));
        }
        let fence =
            i64::try_from(reference.origin_fence).map_err(|_| invalid("sealed mint fence"))?;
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
        if !outbox
            .reference_payable_mint(session, &row, origin, mint)
            .await
            .map_err(debt_error)?
        {
            continue;
        }
        let authority = decode_sealed_credential_authority(&row).map_err(debt_error)?;
        let connection = if let Some(authority) = authority {
            let entry = authority
                .targets
                .into_iter()
                .find(|entry| &entry.target == mint)
                .ok_or_else(|| invalid("sealed mint authority target"))?;
            entry.connection_ref
        } else {
            None
        };
        return Ok(Some(connection));
    }
    Ok(None)
}

fn debt_error(error: WriterError) -> ApplyError {
    match error {
        WriterError::Mongo(error) => ApplyError::Driver(error),
        _ => invalid("sealed mint retirement authority"),
    }
}
