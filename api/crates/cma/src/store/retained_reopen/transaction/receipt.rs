use layer2_core::sandbox::{
    lifecycle::MajorOpKind, RetainedReopenReceipt, Sandbox, SandboxStoreError,
};
use mongodb::bson::{Bson, Document};

use super::{operation_id, read_sandbox, FIELD, OPERATION_PREFIX};

// Replay can identify a numbered admission after the lease and event pointer advance.
pub(in crate::store::retained_reopen) const ADMITTED_FENCE_FIELD: &str =
    "idle_reopen_admitted_fence";

pub(in crate::store::retained_reopen) fn read_receipt(
    row: &Document,
) -> Result<Option<RetainedReopenReceipt>, SandboxStoreError> {
    let parent = read_sandbox(row)?;
    let Some(value) = row.get(FIELD) else {
        return Ok(None);
    };
    let receipt: RetainedReopenReceipt = mongodb::bson::deserialize_from_bson(value.clone())
        .map_err(|_| SandboxStoreError::Corrupt("retained reopening receipt is invalid".into()))?;
    validate_receipt(&receipt, &parent, admitted_fence(row)?)?;
    Ok(Some(receipt))
}

pub(in crate::store::retained_reopen) fn validate_receipt(
    receipt: &RetainedReopenReceipt,
    parent: &Sandbox,
    admitted: Option<u64>,
) -> Result<(), SandboxStoreError> {
    if receipt.version != 1
        || receipt.sandbox_id != parent.id
        || receipt.owner != parent.owner
        || receipt.expected_revision.checked_add(1) != Some(receipt.accepted.revision)
        || receipt.accepted.revision > parent.revision
        || [
            &receipt.key_sha256,
            &receipt.snapshot_sha256,
            &receipt.result_sha256,
        ]
        .iter()
        .any(|hash| {
            hash.len() != 64
                || !hash
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
        || layer2_core::seconds_from_rfc3339(&receipt.accepted.accepted_at).is_none()
        || !receipt_has_operation_authority(receipt, parent, admitted)
    {
        return Err(SandboxStoreError::Corrupt(
            "retained reopening receipt authority is invalid".into(),
        ));
    }
    Ok(())
}

pub(in crate::store::retained_reopen) fn admitted_fence(
    row: &Document,
) -> Result<Option<u64>, SandboxStoreError> {
    match row.get(ADMITTED_FENCE_FIELD) {
        None => Ok(None),
        Some(Bson::Int64(fence)) if *fence > 0 => Ok(Some(*fence as u64)),
        Some(_) => Err(SandboxStoreError::Corrupt(
            "retained reopening admission fence is invalid".into(),
        )),
    }
}

pub(in crate::store::retained_reopen) fn numbered_fence(
    receipt: &RetainedReopenReceipt,
) -> Option<u64> {
    receipt
        .accepted
        .operation_id
        .strip_prefix(OPERATION_PREFIX)?
        .rsplit_once(':')
        .and_then(|(_, fence)| fence.parse::<u64>().ok())
        .filter(|fence| *fence > 0)
}

fn receipt_has_operation_authority(
    receipt: &RetainedReopenReceipt,
    parent: &Sandbox,
    admitted: Option<u64>,
) -> bool {
    let Some(fence) = numbered_fence(receipt) else {
        return admitted.is_none() && historical_receipt_has_authority(receipt, parent);
    };
    admitted.is_none_or(|expected| expected == fence)
        && receipt.accepted.operation_id
            == operation_id(
                parent,
                receipt.expected_revision,
                &receipt.key_sha256,
                fence,
            )
        && parent.operation_lease().is_some_and(|lease| {
            if lease.op_id == receipt.accepted.operation_id {
                lease.op_kind == MajorOpKind::ReviveSandbox && lease.originating_fence() == fence
            } else {
                receipt.accepted.revision < parent.revision && lease.originating_fence() > fence
            }
        })
}

fn historical_receipt_has_authority(receipt: &RetainedReopenReceipt, parent: &Sandbox) -> bool {
    let prefix = format!("sandbox-lifecycle-v1:{}:", parent.id);
    let Some(generation) = receipt
        .accepted
        .operation_id
        .strip_prefix(&prefix)
        .and_then(|generation| generation.parse::<u64>().ok())
        .filter(|generation| (1..parent.lifecycle.next_authority).contains(generation))
    else {
        return false;
    };
    receipt.accepted.operation_id == format!("{prefix}{generation}")
        && (receipt.accepted.revision < parent.revision
            || generation.checked_add(1) == Some(parent.lifecycle.next_authority))
        && parent.operation_lease().is_none_or(|lease| {
            lease.op_id
                != operation_id(
                    parent,
                    receipt.expected_revision,
                    &receipt.key_sha256,
                    lease.originating_fence(),
                )
                && (lease.op_id != receipt.accepted.operation_id
                    || lease.op_kind == MajorOpKind::ReviveSandbox)
        })
}
