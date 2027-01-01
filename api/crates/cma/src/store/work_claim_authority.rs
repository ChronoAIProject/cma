//! Use Core Store's ordinary work selectors at the existing application call sites.
#[cfg(test)]
pub(super) use cma_core_store::work_claim_authority::CANONICAL_TIME;
pub(super) use cma_core_store::work_claim_authority::{
    eligible, sandbox_claim, without_ledger_maintenance, workspace_claim, LEDGER_MAINTENANCE_FIELD,
};
