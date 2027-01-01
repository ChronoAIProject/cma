use super::{LedgerRecoveryDispositionV1, LEDGER_RECOVERY_PLAN_FORMAT};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
use super::super::ledger_maintenance::ledger_validation_answer;
#[cfg(verus_keep_ghost)]
include!("agent_ledger_recovery_validation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LedgerRecoveryEvidence<'a, Binding> {
    pub format: &'a str,
    pub operation_id: &'a str,
    pub binding: &'a Binding,
    pub original_sandbox: &'a str,
    pub source_agent: &'a str,
    pub source_revision: u64,
    pub command_lane_revision: u64,
    pub receipts: [&'a str; 6],
    pub disposition: LedgerRecoveryDispositionV1,
    pub successor: Option<(&'a str, &'a str)>,
}

// Rule — A ledger recovery plan requires its original identities, binding, revisions, six valid digests and exactly the successor allowed by its disposition.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    requires ledger_recovery_plan_answers(evidence, identity_valid, binding_valid, receipt_digests_valid),
    ensures ledger_recovery_plan_rule(evidence, identity_valid, binding_valid, receipt_digests_valid, accepted),
))]
pub fn ledger_recovery_plan_valid<'a, Binding, CheckIdentity, CheckBinding, CheckReceipts>(
    evidence: &LedgerRecoveryEvidence<'a, Binding>,
    identity_valid: CheckIdentity,
    binding_valid: CheckBinding,
    receipt_digests_valid: CheckReceipts,
) -> bool
where
    CheckIdentity: Fn(&'a str) -> bool,
    CheckBinding: FnOnce(&'a Binding) -> bool,
    CheckReceipts: FnOnce([&'a str; 6]) -> bool,
{
    use LedgerRecoveryDispositionV1::*;
    evidence.format == LEDGER_RECOVERY_PLAN_FORMAT
        && identity_valid(evidence.operation_id)
        && binding_valid(evidence.binding)
        && identity_valid(evidence.source_agent)
        && evidence.source_revision != 0
        && evidence.command_lane_revision != 0
        && receipt_digests_valid(evidence.receipts)
        && match (evidence.disposition, evidence.successor) {
            (MigrateToNewResources, Some((sandbox, agent))) => {
                identity_valid(sandbox) && identity_valid(agent)
                    && sandbox != evidence.original_sandbox && agent != evidence.source_agent
            }
            (PreserveHeld | SameAgentRetry, None) => true,
            _ => false,
        }
}
