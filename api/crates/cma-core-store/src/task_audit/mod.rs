//! Cohort selection, reporting, and read timing for the task audit.

mod cohort;
pub mod cohort_rules;
mod evidence;
pub mod evidence_rules;
mod evidence_timing;
mod report;
pub mod rules;
mod selection;
mod timing;

pub use evidence::{undispatched, AuditEvidencePort};
pub use evidence_timing::{measure as measure_evidence_read, EvidenceRead};
pub use report::{Entry, Report};
pub use selection::Selection;
pub use timing::{sample, Phase, SampleTiming};

type Result<T> = std::result::Result<T, &'static str>;
