use cma_conversation_types::sandbox::agent_io::AgentResponseStatus;
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("revive_interruption_rules_spec.rs");

/// Select the current newly admitted destructive control for the durable interruption.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_interruption_control_result(previous_fence, lease, result)))]
pub fn revive_interruption_control(
    previous_fence: u64,
    lease: Option<&ActiveOpLease>,
) -> Option<&ActiveOpLease> {
    let lease = lease?;
    let observed = lease.observe();
    if matches!(
        observed.kind,
        MajorOpKind::StopAgent | MajorOpKind::DeleteAgent
    ) && matches!(observed.phase, OpExecPhase::Executing)
        && !observed.id.is_empty()
        && observed.fence > previous_fence
    {
        Some(lease)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WakeInterruptionCommand {
    pub status: AgentResponseStatus,
    pub revision: u64,
    pub cursor: u64,
    pub lease: bool,
    pub dispatch: bool,
    pub failure: bool,
    pub observation: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WakeInterruption {
    PreserveCancellation,
    Refuse,
    RevisionOverflow,
    Cancel { revision: u64 },
}

/// Preserve an existing cancellation, otherwise cancel only an unexecuted command covered by the cutoff.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_interruption_plan_result(command, cutoff, result)))]
pub fn revive_interruption_plan(command: WakeInterruptionCommand, cutoff: u64) -> WakeInterruption {
    if command.lease || command.dispatch || command.failure || command.observation {
        return WakeInterruption::Refuse;
    }
    match command.status {
        AgentResponseStatus::Cancelled => WakeInterruption::PreserveCancellation,
        AgentResponseStatus::Queued if command.revision > 0 && command.cursor <= cutoff => {
            match command.revision.checked_add(1) {
                Some(revision) => WakeInterruption::Cancel { revision },
                None => WakeInterruption::RevisionOverflow,
            }
        }
        _ => WakeInterruption::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WakeInterruptionReceipt<'a> {
    pub map_key: &'a str,
    pub command: &'a str,
    pub agent: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WakeReceiptSelection {
    Ignore,
    ConflictingKey,
    Stage,
}

/// Select only an authenticated operation origin for the controlled Agent and exact ledger key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_interruption_receipt_result(agent, receipt, result)))]
pub fn revive_interruption_receipt(
    agent: &str,
    receipt: WakeInterruptionReceipt<'_>,
) -> WakeReceiptSelection {
    if agent != receipt.agent {
        WakeReceiptSelection::Ignore
    } else if receipt.map_key != receipt.command {
        WakeReceiptSelection::ConflictingKey
    } else {
        WakeReceiptSelection::Stage
    }
}

/// Decide every observed receipt in source order before staging any command write.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_interruption_set_result(agent, receipts, result)))]
pub fn revive_interruption_set(
    agent: &str,
    receipts: &[WakeInterruptionReceipt<'_>],
) -> Result<Vec<bool>, usize> {
    let mut staged = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= receipts.len(),
            staged@.len() == index,
            forall |i: int| 0 <= i < index ==> !bad_wake_key(agent, #[trigger] receipts@[i]),
            forall |i: int| 0 <= i < index ==> (#[trigger] staged@[i]) == same_wake_agent(agent, receipts@[i]),
        decreases receipts.len() - index,
    ))]
    while index < receipts.len() {
        match revive_interruption_receipt(agent, receipts[index]) {
            WakeReceiptSelection::Ignore => staged.push(false),
            WakeReceiptSelection::ConflictingKey => return Err(index),
            WakeReceiptSelection::Stage => staged.push(true),
        }
        index += 1;
    }
    Ok(staged)
}
