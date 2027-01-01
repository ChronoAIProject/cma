//! Cohort selection, reporting, and read timing for the task audit.

mod cli;
pub mod cli_rules;
mod cohort;
pub mod cohort_rules;
mod evidence;
pub mod evidence_rules;
mod evidence_timing;
mod report;
pub mod rules;
mod selection;
mod snapshot;
mod stored_evidence;
mod timing;

pub use cli::{write_audit_artifact, AuditArtifactPort, AuditArtifactSummary};
pub use evidence::{undispatched, AuditEvidencePort};
pub use evidence_timing::measure as measure_evidence_read;
pub use report::{Entry, Report};
pub use rules::EvidenceRead;
pub use selection::Selection;
pub use snapshot::AuditSnapshotPort;
pub use stored_evidence::StoredEvidence;
pub use timing::{sample, Phase, SampleTiming};

type Result<T> = std::result::Result<T, &'static str>;
