//! Closed labels: callers cannot supply resource identities or error strings.
use layer2_core::sandbox::lifecycle::MajorOpKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::store) enum ScanCaller {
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
pub(super) const CALLERS: [ScanCaller; 21] = [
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
    pub(super) fn index(self) -> usize {
        match self {
            Self::WorkerPublication(kind) => operation_label(kind).0,
            Self::CapacitySettlement(kind) => 5 + operation_label(kind).0,
            Self::RuntimeReconciliation => 10,
            Self::RecoveryProof => 11,
            Self::InactivityProof => 12,
            Self::TitleDiscovery => 13,
            Self::PublicWindowPrefix => 14,
            Self::ConversationPublication => 15,
            Self::Checkpoint => 16,
            Self::CommandAdmission => 17,
            Self::UnknownCommitProof => 18,
            Self::Other => 19,
            Self::CommandReconciliation => 20,
        }
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::WorkerPublication(_) => "worker_publication",
            Self::CapacitySettlement(_) => "capacity_settlement",
            Self::RuntimeReconciliation => "runtime_reconciliation",
            Self::RecoveryProof => "recovery_proof",
            Self::InactivityProof => "inactivity_proof",
            Self::TitleDiscovery => "title_discovery",
            Self::PublicWindowPrefix => "public_window_prefix",
            Self::ConversationPublication => "conversation_publication",
            Self::Checkpoint => "checkpoint",
            Self::CommandAdmission => "command_admission",
            Self::CommandReconciliation => "command_reconciliation",
            Self::UnknownCommitProof => "unknown_commit_proof",
            Self::Other => "other",
        }
    }
    pub(in crate::store) fn worker_step(self) -> &'static str {
        match self {
            Self::WorkerPublication(kind) | Self::CapacitySettlement(kind) => {
                operation_label(kind).1
            }
            _ => "not_applicable",
        }
    }
}

fn operation_label(kind: MajorOpKind) -> (usize, &'static str) {
    match kind {
        MajorOpKind::StartAgent => (0, "start_agent"),
        MajorOpKind::Turn => (1, "turn"),
        MajorOpKind::StopAgent => (2, "stop_agent"),
        MajorOpKind::RestartAgent => (3, "restart_agent"),
        MajorOpKind::DeleteAgent => (4, "delete_agent"),
        _ => unreachable!("only Agent operations publish Agent history"),
    }
}
