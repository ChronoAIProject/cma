use layer2_core::sandbox::{
    lifecycle::MajorOpKind, RetainedReopenReceipt, Sandbox, SandboxStoreError,
};
use mongodb::bson::{Bson, Document};

use layer2_core::DeterministicKeyTree;

pub mod rules;
use self::rules::{
    reopen_decimal, reopen_envelope, reopen_historical_authority, reopen_numbered_authority,
    reopen_numbered_suffix, stored_reopen_fence, HistoricalAuthority, ReceiptEnvelope,
    ReceiptLease, ReceiptParent, StoredFence,
};

pub const RECEIPT_FIELD: &str = "retained_reopen_receipt_v1";
pub const OPERATION_PREFIX: &str = "retained-reopen:";

// Replay can identify a numbered admission after the lease and event pointer advance.
pub const ADMITTED_FENCE_FIELD: &str = "idle_reopen_admitted_fence";

// formal: core — Deserialize the original BSON field and call the authority validator after the parent decoder. | sandbox_storage::reopen_receipt::rules::reopen_envelope
pub fn read_receipt(
    row: &Document,
    read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
) -> Result<Option<RetainedReopenReceipt>, SandboxStoreError> {
    let parent = read_sandbox(row)?;
    let Some(value) = row.get(RECEIPT_FIELD) else {
        return Ok(None);
    };
    let receipt: RetainedReopenReceipt = mongodb::bson::deserialize_from_bson(value.clone())
        .map_err(|_| SandboxStoreError::Corrupt("retained reopening receipt is invalid".into()))?;
    validate_receipt(&receipt, &parent, admitted_fence(row)?)?;
    Ok(Some(receipt))
}

// formal: core — Project the actual receipt and parent fields and enforce both envelope and operation authority. | sandbox_storage::reopen_receipt::rules::reopen_envelope
pub fn validate_receipt(
    receipt: &RetainedReopenReceipt,
    parent: &Sandbox,
    admitted: Option<u64>,
) -> Result<(), SandboxStoreError> {
    if !reopen_envelope(
        ReceiptEnvelope {
            version: receipt.version,
            sandbox: receipt.sandbox_id.as_str(),
            owner: receipt.owner.as_str(),
            predecessor: receipt.expected_revision,
            revision: receipt.accepted.revision,
            key: receipt.key_sha256.as_bytes(),
            snapshot: receipt.snapshot_sha256.as_bytes(),
            result: receipt.result_sha256.as_bytes(),
            accepted_at: layer2_core::seconds_from_rfc3339(&receipt.accepted.accepted_at),
        },
        ReceiptParent {
            sandbox: parent.id.as_str(),
            owner: parent.owner.as_str(),
            revision: parent.revision,
        },
    ) || !receipt_has_operation_authority(receipt, parent, admitted)
    {
        return Err(SandboxStoreError::Corrupt(
            "retained reopening receipt authority is invalid".into(),
        ));
    }
    Ok(())
}

// formal: core — Project BSON field presence and width and render the fixed corruption error. | sandbox_storage::reopen_receipt::rules::stored_reopen_fence
pub fn admitted_fence(row: &Document) -> Result<Option<u64>, SandboxStoreError> {
    let stored = match row.get(ADMITTED_FENCE_FIELD) {
        None => StoredFence::Absent,
        Some(Bson::Int64(value)) => StoredFence::Long(*value),
        Some(_) => StoredFence::Other,
    };
    stored_reopen_fence(stored).map_err(|_| {
        SandboxStoreError::Corrupt("retained reopening admission fence is invalid".into())
    })
}

// formal: core — Locate the numbered suffix before decoding its decimal fence. | sandbox_storage::reopen_receipt::rules::reopen_numbered_suffix
pub fn numbered_fence(receipt: &RetainedReopenReceipt) -> Option<u64> {
    let operation = receipt.accepted.operation_id.as_bytes();
    let offset = reopen_numbered_suffix(operation, OPERATION_PREFIX.as_bytes())?;
    reopen_decimal(&operation[offset..])
}

// formal: core — Project the retained lease and delegate numbered authority. | sandbox_storage::reopen_receipt::rules::reopen_numbered_authority
fn receipt_has_operation_authority(
    receipt: &RetainedReopenReceipt,
    parent: &Sandbox,
    admitted: Option<u64>,
) -> bool {
    let lease = parent.operation_lease().map(|lease| ReceiptLease {
        operation: &lease.op_id,
        origin: lease.originating_fence(),
        revive: lease.op_kind == MajorOpKind::ReviveSandbox,
    });
    let operation = receipt.accepted.operation_id.as_str();
    let Some(fence) = numbered_fence(receipt) else {
        return historical_receipt_has_authority(receipt, parent, admitted, lease);
    };
    reopen_numbered_authority(
        operation,
        &operation_id(
            parent,
            receipt.expected_revision,
            &receipt.key_sha256,
            fence,
        ),
        fence,
        admitted,
        receipt.accepted.revision,
        parent.revision,
        lease,
    )
}

// formal: core — Render the stored identifier framing and delegate historical authority. | sandbox_storage::reopen_receipt::rules::reopen_historical_authority
fn historical_receipt_has_authority(
    receipt: &RetainedReopenReceipt,
    parent: &Sandbox,
    admitted: Option<u64>,
    lease: Option<ReceiptLease<'_>>,
) -> bool {
    let operation = receipt.accepted.operation_id.as_str();
    let prefix = format!("sandbox-lifecycle-v1:{}:", parent.id);
    let Some(generation) = operation
        .strip_prefix(&prefix)
        .and_then(|generation| reopen_decimal(generation.as_bytes()))
    else {
        return false;
    };
    let numbered_lease = lease.map(|current| {
        operation_id(
            parent,
            receipt.expected_revision,
            &receipt.key_sha256,
            current.origin,
        )
    });
    reopen_historical_authority(
        HistoricalAuthority {
            operation,
            canonical: &format!("{prefix}{generation}"),
            generation,
            next_authority: parent.lifecycle.next_authority,
            receipt_revision: receipt.accepted.revision,
            parent_revision: parent.revision,
        },
        admitted,
        lease,
        numbered_lease.as_deref(),
    )
}

// formal: no decision — Format the fixed namespace and fields around the existing key derivation.
pub fn operation_id(sandbox: &Sandbox, revision: u64, key_sha256: &str, fence: u64) -> String {
    let key = format!("{}:{revision}:{key_sha256}", sandbox.id);
    let id =
        DeterministicKeyTree::ingress_scope_key(sandbox.owner.as_str(), "retained-reopen", &key);
    format!("{OPERATION_PREFIX}{id}:{fence}")
}
