//! Definitions that move to `cma-core-store`.

use super::*;

pub(in crate::store) fn retired_purge_claim(
    sandbox: &Sandbox,
    retirement: &SealedRetirement,
    mut work: Document,
) -> Result<Option<Document>, SandboxStoreError> {
    let lease = &retirement.op_lease;
    if sandbox.status != SandboxStatus::Retired
        || sandbox.owner != retirement.owner
        || sandbox.operation_lease() != Some(lease)
        || lease.op_kind != MajorOpKind::RetireSandbox
    {
        return Ok(None);
    }
    let Some(purge_after) = sandbox.purge_after.as_deref() else {
        return Ok(None);
    };
    let deadline =
        DateTime::parse_rfc3339_str(purge_after).map_err(|_| SandboxStoreError::Conflict)?;
    work.remove("work_pending");
    Ok(Some(doc! {"$and": [work, {
        "status": "retired",
        "owner": retirement.owner.as_str(),
        "shard_id": i32::from(retirement.shard_id),
        "purge_after": purge_after,
        "op_lease": crate::store::sandbox_mongo::record_bson(lease)
            .map_err(SandboxStoreError::Corrupt)?,
        "retirement_seal.receipt": {"$type": "object"},
        (super::super::super::sandbox_claims::FIELD): {"$exists": false},
        "$expr": {"$lte": [deadline, "$$NOW"]},
    }]}))
}
