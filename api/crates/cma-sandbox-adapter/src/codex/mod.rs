//! Fixed diagnostics for the bundled Codex provider.

pub mod config;
pub mod config_policy;
pub mod recovery_refusal_code;

pub mod home;
pub mod home_identity;
pub mod home_plan;
pub mod prepared_paths;

pub mod adapter;
mod construction;
pub mod filesystem;
pub mod filesystem_policy;
pub mod history_policy;
pub mod hosted_runtime;
pub mod hosted_runtime_policy;
pub mod prepared_adoption_policy;
pub mod provider;
pub mod recovery;
pub mod recovery_policy;

pub mod live;
pub(crate) use live::{CodexAdapter, CodexSandboxSpec};
