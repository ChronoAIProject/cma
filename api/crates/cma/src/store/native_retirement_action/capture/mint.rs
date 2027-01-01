use crate::store::outbox_debts::DebtOriginExt as _;
use super::{invalid, DebtRef, GuardRef, Origin, RetirementApplyError};
use crate::store::outbox_debts::DebtResource;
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
    cma_core_store::sandbox_storage::retirement_credential_marker::require_accounted_marker(
        parent, accounted,
    )
    .map_err(invalid)
}
