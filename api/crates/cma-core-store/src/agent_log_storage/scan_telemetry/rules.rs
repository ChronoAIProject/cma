//! How the work of one complete log scan is timed, paused and named.
use cma_sandbox_domain::lease::MajorOpKind;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The clock is read once for this many checkpoints.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const CLOCK_STRIDE: u8 = 8;

/// Only an enabled budget is ever due, and only for a section that runs.
#[cfg_attr(verus_keep_ghost, verus_spec(due =>
    ensures scan_yield_due_rule(enabled, elapsed, budget, due),
))]
pub fn yield_due(enabled: bool, elapsed: Option<u128>, budget: u128) -> bool {
    match elapsed {
        Some(elapsed) => enabled && elapsed >= budget,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckpointStep {
    /// Without a budget nothing is counted.
    Skip,
    Count(u8),
    /// Read the clock and count from zero again.
    ReadClock,
}

/// A disabled budget never counts. An enabled one reads the clock at every eighth checkpoint.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures scan_checkpoint_rule(enabled, counted, step),
))]
pub fn checkpoint_step(enabled: bool, counted: u8) -> CheckpointStep {
    if !enabled {
        CheckpointStep::Skip
    } else if counted < CLOCK_STRIDE - 1 {
        CheckpointStep::Count(counted + 1)
    } else {
        CheckpointStep::ReadClock
    }
}

/// A longer time replaces the longest one so far.
#[cfg_attr(verus_keep_ghost, verus_spec(replaces =>
    ensures scan_longest_rule(longest, measured, replaces),
))]
pub fn replaces_longest(longest: u128, measured: u128) -> bool {
    measured > longest
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PollStep {
    /// The executor waits now, so the section ends.
    Suspend,
    Measure,
    Keep,
}

/// Waiting always ends a section. A finished poll is measured only on request.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures scan_poll_rule(pending, measured, step)))]
pub fn poll_step(pending: bool, measured: bool) -> PollStep {
    if pending {
        PollStep::Suspend
    } else if measured {
        PollStep::Measure
    } else {
        PollStep::Keep
    }
}

/// The five operations that publish Agent history.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AgentOperation {
    Start,
    Turn,
    Stop,
    Restart,
    Delete,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CallerKind {
    WorkerPublication(AgentOperation),
    CapacitySettlement(AgentOperation),
    RuntimeReconciliation,
    RecoveryProof,
    InactivityProof,
    TitleDiscovery,
    PublicWindowPrefix,
    ConversationPublication,
    Checkpoint,
    CommandAdmission,
    CommandReconciliation,
    UnknownCommitProof,
    Other,
}

/// Any other operation never publishes Agent history.
#[cfg_attr(verus_keep_ghost, verus_spec(operation => ensures scan_agent_operation_rule(kind, operation)))]
pub fn agent_operation(kind: MajorOpKind) -> Option<AgentOperation> {
    match kind {
        MajorOpKind::StartAgent => Some(AgentOperation::Start),
        MajorOpKind::Turn => Some(AgentOperation::Turn),
        MajorOpKind::StopAgent => Some(AgentOperation::Stop),
        MajorOpKind::RestartAgent => Some(AgentOperation::Restart),
        MajorOpKind::DeleteAgent => Some(AgentOperation::Delete),
        _ => None,
    }
}

/// Who asked for a scan. A worker scan names the operation that owns the publication.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScanCaller {
    WorkerPublication(MajorOpKind),
    CapacitySettlement(MajorOpKind),
    RuntimeReconciliation,
    RecoveryProof,
    InactivityProof,
    TitleDiscovery,
    PublicWindowPrefix,
    ConversationPublication,
    Checkpoint,
    CommandAdmission,
    CommandReconciliation,
    UnknownCommitProof,
    Other,
}

/// Only the proof of a command reads its whole log in one batch.
#[cfg_attr(verus_keep_ghost, verus_spec(batch => ensures scan_batch_rule(caller, complete, batch)))]
pub fn scan_batch(caller: ScanCaller, complete: u32) -> Option<u32> {
    match caller {
        ScanCaller::CommandReconciliation => Some(complete),
        _ => None,
    }
}

/// Each caller keeps its own kind. An operation without Agent history has none.
#[cfg_attr(verus_keep_ghost, verus_spec(kind => ensures scan_caller_kind_rule(caller, kind)))]
pub fn caller_kind(caller: ScanCaller) -> Option<CallerKind> {
    let kind = match caller {
        ScanCaller::WorkerPublication(kind) => match agent_operation(kind) {
            Some(operation) => CallerKind::WorkerPublication(operation),
            None => return None,
        },
        ScanCaller::CapacitySettlement(kind) => match agent_operation(kind) {
            Some(operation) => CallerKind::CapacitySettlement(operation),
            None => return None,
        },
        ScanCaller::RuntimeReconciliation => CallerKind::RuntimeReconciliation,
        ScanCaller::RecoveryProof => CallerKind::RecoveryProof,
        ScanCaller::InactivityProof => CallerKind::InactivityProof,
        ScanCaller::TitleDiscovery => CallerKind::TitleDiscovery,
        ScanCaller::PublicWindowPrefix => CallerKind::PublicWindowPrefix,
        ScanCaller::ConversationPublication => CallerKind::ConversationPublication,
        ScanCaller::Checkpoint => CallerKind::Checkpoint,
        ScanCaller::CommandAdmission => CallerKind::CommandAdmission,
        ScanCaller::CommandReconciliation => CallerKind::CommandReconciliation,
        ScanCaller::UnknownCommitProof => CallerKind::UnknownCommitProof,
        ScanCaller::Other => CallerKind::Other,
    };
    Some(kind)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OperationLabel {
    pub index: usize,
    pub step: &'static str,
}

/// Each operation has its own place and its own step name.
#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures scan_operation_label_rule(operation, label)))]
pub fn operation_label(operation: AgentOperation) -> OperationLabel {
    let (index, step) = match operation {
        AgentOperation::Start => (0, "start_agent"),
        AgentOperation::Turn => (1, "turn"),
        AgentOperation::Stop => (2, "stop_agent"),
        AgentOperation::Restart => (3, "restart_agent"),
        AgentOperation::Delete => (4, "delete_agent"),
    };
    OperationLabel { index, step }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CallerLabel {
    pub index: usize,
    pub name: &'static str,
    pub step: &'static str,
}

/// Each caller has its own counter and a fixed name. Only two of them name a worker step.
#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures scan_caller_label_rule(caller, label)))]
pub fn caller_label(caller: CallerKind) -> CallerLabel {
    let (index, name) = match caller {
        CallerKind::WorkerPublication(operation) => {
            let OperationLabel { index, step } = operation_label(operation);
            return CallerLabel {
                index,
                name: "worker_publication",
                step,
            };
        }
        CallerKind::CapacitySettlement(operation) => {
            let OperationLabel { index, step } = operation_label(operation);
            return CallerLabel {
                index: 5 + index,
                name: "capacity_settlement",
                step,
            };
        }
        CallerKind::RuntimeReconciliation => (10, "runtime_reconciliation"),
        CallerKind::RecoveryProof => (11, "recovery_proof"),
        CallerKind::InactivityProof => (12, "inactivity_proof"),
        CallerKind::TitleDiscovery => (13, "title_discovery"),
        CallerKind::PublicWindowPrefix => (14, "public_window_prefix"),
        CallerKind::ConversationPublication => (15, "conversation_publication"),
        CallerKind::Checkpoint => (16, "checkpoint"),
        CallerKind::CommandAdmission => (17, "command_admission"),
        CallerKind::UnknownCommitProof => (18, "unknown_commit_proof"),
        CallerKind::Other => (19, "other"),
        CallerKind::CommandReconciliation => (20, "command_reconciliation"),
    };
    CallerLabel {
        index,
        name,
        step: "not_applicable",
    }
}

/// The place in the counters and the public name of one outcome.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OutcomeLabel {
    pub index: usize,
    pub name: &'static str,
}

/// Only a scan that reached its end counts as a success.
#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures scan_outcome_rule(success, label)))]
pub fn outcome_label(success: bool) -> OutcomeLabel {
    if success {
        OutcomeLabel {
            index: 1,
            name: "success",
        }
    } else {
        OutcomeLabel {
            index: 0,
            name: "failed",
        }
    }
}

/// A counter without a new scan is not reported again.
#[cfg_attr(verus_keep_ghost, verus_spec(report => ensures scan_report_rule(changed, success, report)))]
pub fn due_report(changed: bool, success: bool) -> Option<OutcomeLabel> {
    if changed {
        Some(outcome_label(success))
    } else {
        None
    }
}

/// A total stays at its largest value and never starts again.
#[cfg_attr(verus_keep_ghost, verus_spec(sum => ensures scan_total_rule(total, delta, sum)))]
pub fn saturated_total(total: u64, delta: u64) -> u64 {
    if delta > u64::MAX - total {
        u64::MAX
    } else {
        total + delta
    }
}

/// Rule — A measured time is counted in full up to the largest counter value.
#[cfg_attr(verus_keep_ghost, verus_spec(counted => ensures scan_micros_rule(elapsed, counted)))]
pub fn counted_micros(elapsed: u128) -> u64 {
    if elapsed < u64::MAX as u128 {
        elapsed as u64
    } else {
        u64::MAX
    }
}
