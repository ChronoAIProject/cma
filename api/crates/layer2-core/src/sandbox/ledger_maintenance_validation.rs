use super::{LedgerMaintenancePhaseV1, LEDGER_MAINTENANCE_FORMAT};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ledger_maintenance_validation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LedgerMaintenanceEvidence<'a, Binding> {
    pub format: &'a str,
    pub binding: &'a Binding,
    pub plan_sha256: &'a str,
    pub record_revision: u64,
    pub phase: LedgerMaintenancePhaseV1,
    pub receipts: [Option<&'a str>; 3],
}

// Rule — A ledger maintenance record needs its original format, valid binding, plan digest, revision and the receipts required by its exact phase.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    requires ledger_maintenance_record_answers(evidence, binding_valid, plan_digest_valid, receipt_digests_valid),
    ensures ledger_maintenance_record_rule(evidence, binding_valid, plan_digest_valid, receipt_digests_valid, accepted),
))]
pub fn ledger_maintenance_record_valid<'a, Binding, CheckBinding, CheckPlan, CheckReceipts>(
    evidence: &LedgerMaintenanceEvidence<'a, Binding>,
    binding_valid: CheckBinding,
    plan_digest_valid: CheckPlan,
    receipt_digests_valid: CheckReceipts,
) -> bool
where
    CheckBinding: FnOnce(&'a Binding) -> bool,
    CheckPlan: FnOnce(&'a str) -> bool,
    CheckReceipts: FnOnce([Option<&'a str>; 3]) -> bool,
{
    use LedgerMaintenancePhaseV1::*;
    evidence.format == LEDGER_MAINTENANCE_FORMAT
        && binding_valid(evidence.binding)
        && plan_digest_valid(evidence.plan_sha256)
        && evidence.record_revision != 0
        && receipt_digests_valid(evidence.receipts)
        && match evidence.phase {
            Requested | Draining | AbortedHeld => evidence.receipts[2].is_none(),
            Excluded => evidence.receipts[0].is_some() && evidence.receipts[2].is_none(),
            BackedUp | Applying | HeldVerified | RestoreHeld => {
                evidence.receipts[0].is_some() && evidence.receipts[1].is_some()
                    && evidence.receipts[2].is_none()
            }
            Released => evidence.receipts[0].is_some() && evidence.receipts[1].is_some()
                && evidence.receipts[2].is_some(),
        }
}
