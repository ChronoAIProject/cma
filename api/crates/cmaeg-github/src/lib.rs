//! Deterministic GitHub webhook validation, authority transitions, and dispatch helpers,
//! independent of gateway services.
mod authority;
mod binding;
mod dispatch;
mod error;
mod filter;
mod identity;
mod payload;
mod projection;
mod signature;
mod task_status;
mod validation;

pub use authority::{
    apply_binding_verification, apply_lifecycle_event, classify_delivery_authority,
    exclude_repository, is_repository_approved, AuthorityError, BindingScope,
    DeliveryAuthorityDecision, LifecycleTransition,
};
pub use binding::{validate_binding, validate_binding_verification};
pub use dispatch::{
    apply_authority_failure_to_pending, backoff, delivery_next_attempt, delivery_pending,
    dispatch_batch, has_pending_dispatch, is_receipt_retention_valid, receipt_retention_limit,
    receipt_status_for_dispatch, DispatchChannel, DispatchLease, DispatchState,
};
pub use error::ValidationError;
pub use filter::{supported_action, valid_ref};
pub use identity::{body_sha256, duplicate_matches, record_identity};
pub use payload::{
    extract_action, extract_installation_id, extract_optional_repository_id,
    extract_repository_context, is_lifecycle_event, validate_event, validate_ping,
    validate_webhook_media_type, webhook_returns_accepted, RepositoryContext,
};
pub use projection::{compact_projection, GithubProjection, GithubRepository, GithubSender};
pub use signature::verify_signature;
pub use task_status::{project_task_status, TaskConsumerState};
pub use validation::{
    validate_display_name, validate_evidence_ref, validate_idempotency_key,
    validate_list_apps_query, validate_retire_app_input, validate_update_app_input,
    validate_verify_app_input,
};
