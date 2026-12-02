//! The acceptance-v2 contract. Authority installation and freshness policy live at
//! the consumer boundary.

mod history;
mod registry;
mod resolve;
mod wire;

pub use history::RecordedSwitchDecision;
pub use registry::{AcceptanceKey, AcceptanceRegistry, AcceptanceSpec, RollbackClass};
pub use resolve::{AcceptanceDecision, DecisionReason, DecisionSource, Readiness};
pub use wire::{
    AcceptanceBinding, AcceptanceDecisions, AcceptanceProfile, AcceptanceProjection,
    AcceptanceVersion, ValidatedAcceptanceSnapshot, ValidationError,
};
