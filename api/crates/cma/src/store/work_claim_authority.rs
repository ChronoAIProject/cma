//! Use Core Store's ordinary work selectors at the existing application call sites.
pub(super) use cma_core_store::work_claim_authority::{
    due_unleased, eligible, sandbox_claim, without_ledger_maintenance, workspace_claim,
    CANONICAL_TIME, LEDGER_MAINTENANCE_FIELD,
};
