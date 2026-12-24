//! Definitions that move to `cma-core-store`.

use super::*;

pub(in super::super) fn sandbox_operation_fence(row: &Document) -> Result<u64, AgentAccessError> {
    match row.get("op_lease") {
        None | Some(Bson::Null) => Ok(0),
        Some(Bson::Document(lease)) => match lease.get("op_fence") {
            Some(Bson::Int32(fence)) if *fence > 0 => Ok(*fence as u64),
            Some(Bson::Int64(fence)) if *fence > 0 => Ok(*fence as u64),
            _ => Err(AgentAccessError::Unavailable),
        },
        _ => Err(AgentAccessError::Unavailable),
    }
}

pub(in crate::store) fn read_sandbox_for_access_grant(
    row: &Document,
) -> Result<Sandbox, SandboxStoreError> {
    sandbox_operation_fence(row)
        .map_err(|_| SandboxStoreError::Corrupt("invalid access grant Sandbox fence".into()))?;
    if row
        .get_document("op_lease")
        .is_ok_and(|lease| lease.len() == 1)
    {
        // A settled operation may retain only its counter. The caller reads
        // the counter from the original row and has no active operation to hydrate.
        let mut aggregate = row.clone();
        aggregate.remove("op_lease");
        return read_sandbox(&aggregate);
    }
    read_sandbox(row)
}
