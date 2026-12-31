//! Verify a stored debt row's immutable envelope against its deterministic key.

use super::settlement::{fence, native_origin};
use super::worker::kind;
use super::*;

#[cfg(test)]
#[path = "stored_identity_tests.rs"]
mod tests;

/// A supplemental retirement credential debt keeps its original seal's
/// operation and fence under its own key. Its decoder verifies that key
/// against the exact newly discovered credential identity.
pub(in crate::store) fn verify_stored_identity(row: &Document) -> Result<(), WriterError> {
    let sandbox = string(row, "sandbox_id")?;
    string(row, "owner_id")?;
    let debt_kind = kind(row)?;
    let origin_fence = fence(row)?;
    let supplemental =
        crate::store::account_erasure::retirement_deferral::supplemental_debt_key(row)?;
    let key = if let Some(key) = supplemental {
        key
    } else if let Some(origin) = native_origin(row)? {
        origin.debt_key(debt_kind)
    } else {
        // A historical row has a defined debt key but no admitted operation ID.
        cma_service_migrations::atomic_lifecycle::debt_key(
            sandbox,
            debt_kind.as_str(),
            origin_fence,
        )
    };
    if string(row, "_id")? != key
        || string(row, "debt_key")? != key
        || integer(row, "shard_id")? != i64::from(sandbox_shard_id(sandbox))
        || integer(row, "attempts")? < 0
    {
        return Err(WriterError::Invalid("stored debt envelope"));
    }
    integer(row, "created_at_ms")?;
    optional_integer(row, "mint_dispatched_at_ms")?;
    optional_integer(row, "pending_activated_at_ms")?;
    integer(row, "next_attempt_at_ms")?;
    status(row)?;
    Ok(())
}
