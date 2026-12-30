// Verification clients call the crate-private rules directly.
pub use context::{evidence, evidence_result};
pub use identity::{ordinary, ordinary_result, ActorKind, Delegation};
pub use recipients::*;
pub use share_links::{incoming_recipient, subject_allowed};
pub use interaction::*;
