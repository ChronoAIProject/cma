//! Trigger and Launch application services over the retained core contracts.

use layer2_core::trigger_domain::*;

mod agent_source;
mod launch_resolution_service;
mod launch_service;
mod launch_service_operations;
mod launch_service_support;
mod prepared_agent_reuse;
mod service_connection_service;
mod standing;
mod trigger_service;
mod visitor_allowance;

pub use launch_service::{
    CreateOrResumeLaunch, LaunchCreateResult, LaunchPolicy, LaunchPolicySource, LaunchService,
    StartLaunch,
};
pub use service_connection_service::{
    CreateServiceConnection, ServiceConnectionService, ServiceConnectionServiceError,
};
pub use trigger_service::{TriggerService, TriggerStatistics};

#[cfg(test)]
#[allow(
    dead_code,
    unused_imports,
    reason = "shared Launch fixtures also drive the external service cases"
)]
#[path = "../../tests/launch_service_tests/internal.rs"]
mod internal_tests;
