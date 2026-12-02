use super::{invalid, DebtRef, GuardRef, Origin, RetirementApplyError};
use crate::store::outbox_debts::{CredentialTarget, DebtResource};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::CompensationDebtKind::CredentialRevoke;
use mongodb::bson::{self, Bson, Document};

pub(super) fn capture_guard(
    parent: &Document,
    retire: &Origin,
    row: &Document,
    reference: DebtRef,
) -> Result<(GuardRef, bool), RetirementApplyError> {
    let predecessor_op = row.get_str("op_id").map_err(invalid)?;
    let current: Option<ActiveOpLease> = parent
        .get("op_lease")
        .filter(|value| **value != Bson::Null)
        .cloned()
        .map(bson::deserialize_from_bson)
        .transpose()
        .map_err(invalid)?;
    let predecessor = current.as_ref().filter(|lease| {
        lease.op_id == predecessor_op
            && matches!(
                lease.op_kind,
                MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox
            )
    });
    let fence = reference.origin_fence;
    let origin = Origin {
        resource: DebtResource::Sandbox(retire.sandbox_id.clone()),
        sandbox_id: retire.sandbox_id.clone(),
        owner_id: retire.owner_id.clone(),
        op_id: predecessor_op.into(),
        op_fence: fence,
        write_fence: predecessor.map_or(fence, |lease| lease.op_fence),
    };
    let mint_key = origin.key_tree().credential_issuance_key();
    if origin.debt_key(CredentialRevoke) != reference.key
        || row
            .get_document("payload")
            .map_err(invalid)?
            .get_str("mint_op_id")
            .ok()
            != Some(mint_key.as_str())
    {
        return Err(invalid("retirement predecessor mint authority conflicts"));
    }
    let prepared = predecessor.is_some_and(|lease| lease.originating_fence() == fence)
        && row.get_document("prepared").is_ok();
    Ok((
        GuardRef {
            origin,
            debt_key: reference.key,
            mint_key,
        },
        prepared,
    ))
}

pub(super) fn require_accounted_marker(
    parent: &Document,
    accounted: bool,
) -> Result<(), RetirementApplyError> {
    let marked = match parent.get("credential_issuance_fence") {
        None | Some(Bson::Int32(0) | Bson::Int64(0)) => false,
        Some(Bson::Int64(marker)) if *marker > 0 => true,
        _ => return Err(invalid("invalid retirement credential issuance fence")),
    };
    // A predecessor guard with no dispatch reservation cannot account for
    // an issuance marker. Refuse the seal before any obligation is cleared.
    if marked && !accounted {
        return Err(invalid(
            "retirement credential issuance fence has no original intent",
        ));
    }
    Ok(())
}

/// Qualify the same historical mint values that the outbox will dispatch.
pub(in super::super) fn read_migrated(
    payload: &Document,
) -> Result<Option<CredentialTarget>, RetirementApplyError> {
    let fields = ["mint_op_id", "provider_identity", "request_digest"];
    if !fields.iter().any(|field| payload.contains_key(field)) {
        return Ok(None);
    }
    let error = || invalid("invalid migrated retirement mint identity");
    let read_identity = |field: &str| {
        payload
            .get_str(field)
            .ok()
            .filter(|value| !value.trim().is_empty() && !value.chars().any(char::is_control))
            .ok_or_else(error)
    };
    let mint_op_id = read_identity("mint_op_id")?;
    let provider_identity = read_identity("provider_identity")?;
    let request_digest = read_identity("request_digest")?;
    if request_digest.len() != 64
        || !request_digest
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(error());
    }
    Ok(Some(CredentialTarget::Mint {
        mint_op_id: mint_op_id.into(),
        provider_identity: provider_identity.into(),
        request_digest: request_digest.into(),
    }))
}
