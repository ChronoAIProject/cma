//! Deterministic GitHub webhook validation, independent of gateway services.
mod binding;
mod error;
mod filter;
mod payload;
mod projection;
mod signature;

pub use binding::{validate_binding, validate_binding_verification};
pub use error::ValidationError;
pub use filter::{supported_action, valid_ref};
pub use payload::{validate_event, validate_ping};
pub use projection::{compact_projection, GithubProjection, GithubRepository, GithubSender};
pub use signature::verify_signature;
