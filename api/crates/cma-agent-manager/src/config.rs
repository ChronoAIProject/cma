//! Configuration rules for the Agent Manager process.

pub mod access_migration;
pub mod access_origins;
pub mod account_deletion;
pub mod activity;
pub mod admission_log;
mod anonymous_public;
pub mod bot_father;
pub mod browser_session;
pub mod config_validation;
pub mod feature_switches;
pub mod features;
pub mod gateway;
pub mod global_admission;
pub mod home_backup;
pub(crate) mod home_backup_subdomain;
pub mod http_connections;
pub mod launch;
pub mod lifecycle_failure;
pub mod migration;
pub mod oauth_resource;
pub mod provider_tool_relay;
pub mod public_owner_sandbox_limit;
pub mod public_streams;
mod quiet_output;
mod rate_default_lease;
pub mod rate_limits;
pub mod repository_runtime_images;
pub mod runtime_migration;
pub mod sandbox_billing;
pub mod staging_sandbox;
pub mod startup_schema;
pub mod suggestion_control;
pub mod usage_billing;
pub mod usage_cursors;

pub use anonymous_public::AnonymousPublicConfig;
pub use rate_limits::RateLimitConfig;
