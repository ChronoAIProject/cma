//! Deterministic GitHub webhook validation, hashing, and dispatch helpers,
//! independent of gateway services.
mod binding;
mod dispatch;
mod error;
mod filter;
mod identity;
mod payload;
mod projection;
mod signature;
mod validation;

pub use binding::{validate_binding, validate_binding_verification};
pub use dispatch::{
    backoff, dispatch_batch, has_pending_dispatch, receipt_status_for_dispatch, DispatchChannel,
    DispatchLease, DispatchState,
};
pub use error::ValidationError;
pub use filter::{supported_action, valid_ref};
pub use identity::{body_sha256, duplicate_matches, record_identity};
pub use payload::{validate_event, validate_ping, validate_webhook_media_type};
pub use projection::{compact_projection, GithubProjection, GithubRepository, GithubSender};
pub use signature::verify_signature;
pub use validation::{
    validate_display_name, validate_evidence_ref, validate_idempotency_key,
    validate_list_apps_query,
};
