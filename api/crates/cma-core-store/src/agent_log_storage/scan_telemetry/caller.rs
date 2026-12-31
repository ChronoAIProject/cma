//! Closed labels: callers cannot supply resource identities or error strings.
pub use super::rules::ScanCaller;
use super::rules::{caller_kind, caller_label, CallerLabel};
use layer2_core::sandbox::lifecycle::MajorOpKind;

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
    // formal: core — Return the place of this caller's counters. | Rust unreachable | Name the caller first. | agent_log_storage::scan_telemetry::rules::caller_label
    pub fn index(self) -> usize {
        self.label().index
    }

    // formal: core — Return the public name of this caller. | Rust unreachable | Name the caller first. | agent_log_storage::scan_telemetry::rules::caller_label
    pub fn name(self) -> &'static str {
        self.label().name
    }

    // formal: core — Return the worker step of this caller. | Rust unreachable | Name the caller first. | agent_log_storage::scan_telemetry::rules::caller_label
    pub fn worker_step(self) -> &'static str {
        self.label().step
    }

    // formal: core — Label only a caller that can publish Agent history. | Rust unreachable | Any other operation is a programming error, as before. Also decided by agent_log_storage::scan_telemetry::rules::caller_label. | agent_log_storage::scan_telemetry::rules::caller_kind
    fn label(self) -> CallerLabel {
        match caller_kind(self) {
            Some(kind) => caller_label(kind),
            None => unreachable!("only Agent operations publish Agent history"),
        }
    }
}
