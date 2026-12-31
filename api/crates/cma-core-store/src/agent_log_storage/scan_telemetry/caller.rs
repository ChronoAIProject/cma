//! Closed labels: callers cannot supply resource identities or error strings.
use super::rules::{caller_label, AgentOperation, CallerKind};
use layer2_core::sandbox::lifecycle::MajorOpKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

// A worker scan is attributed to the operation that owns the publication.
pub const CALLERS: [ScanCaller; 21] = [
    ScanCaller::WorkerPublication(MajorOpKind::StartAgent),
    ScanCaller::WorkerPublication(MajorOpKind::Turn),
    ScanCaller::WorkerPublication(MajorOpKind::StopAgent),
    ScanCaller::WorkerPublication(MajorOpKind::RestartAgent),
    ScanCaller::WorkerPublication(MajorOpKind::DeleteAgent),
    ScanCaller::CapacitySettlement(MajorOpKind::StartAgent),
    ScanCaller::CapacitySettlement(MajorOpKind::Turn),
    ScanCaller::CapacitySettlement(MajorOpKind::StopAgent),
    ScanCaller::CapacitySettlement(MajorOpKind::RestartAgent),
    ScanCaller::CapacitySettlement(MajorOpKind::DeleteAgent),
    ScanCaller::RuntimeReconciliation,
    ScanCaller::RecoveryProof,
    ScanCaller::InactivityProof,
    ScanCaller::TitleDiscovery,
    ScanCaller::PublicWindowPrefix,
    ScanCaller::ConversationPublication,
    ScanCaller::Checkpoint,
    ScanCaller::CommandAdmission,
    ScanCaller::UnknownCommitProof,
    ScanCaller::Other,
    ScanCaller::CommandReconciliation,
];

impl ScanCaller {
    // formal: core — Return the place of this caller's counters. | layer2_core MajorOpKind | Name the caller first. | agent_log_storage::scan_telemetry::rules::caller_label
    pub fn index(self) -> usize {
        caller_label(caller_kind(self)).index
    }

    // formal: core — Return the public name of this caller. | layer2_core MajorOpKind | Name the caller first. | agent_log_storage::scan_telemetry::rules::caller_label
    pub fn name(self) -> &'static str {
        caller_label(caller_kind(self)).name
    }

    // formal: core — Return the worker step of this caller. | layer2_core MajorOpKind | Name the caller first. | agent_log_storage::scan_telemetry::rules::caller_label
    pub fn worker_step(self) -> &'static str {
        caller_label(caller_kind(self)).step
    }
}

// formal: blocked — Name each caller and the operation it works for. | layer2_core MajorOpKind | Decided by rules::caller_label from this view. | agent_log_scan_telemetry::every_caller_is_seen_as_its_own_kind
#[doc(hidden)]
pub fn caller_kind(caller: ScanCaller) -> CallerKind {
    match caller {
        ScanCaller::WorkerPublication(kind) => CallerKind::WorkerPublication(agent_operation(kind)),
        ScanCaller::CapacitySettlement(kind) => {
            CallerKind::CapacitySettlement(agent_operation(kind))
        }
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
    }
}

// formal: blocked — Name the five operations that publish Agent history. | layer2_core MajorOpKind | Any other operation is a programming error, as before. | agent_log_scan_telemetry::every_caller_is_seen_as_its_own_kind
fn agent_operation(kind: MajorOpKind) -> AgentOperation {
    match kind {
        MajorOpKind::StartAgent => AgentOperation::Start,
        MajorOpKind::Turn => AgentOperation::Turn,
        MajorOpKind::StopAgent => AgentOperation::Stop,
        MajorOpKind::RestartAgent => AgentOperation::Restart,
        MajorOpKind::DeleteAgent => AgentOperation::Delete,
        _ => unreachable!("only Agent operations publish Agent history"),
    }
}
