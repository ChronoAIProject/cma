//! Codex-specific configuration, home layout, and bridge launch.

mod config;
mod connections;
mod construction;
pub(crate) mod deliverable_output;
pub use construction::{CodexAdapter, CodexSandboxSpec};
mod filesystem;
mod home;
mod hosted_runtime;
mod recovery;
use hosted_runtime::CodexRuntime;

use std::sync::Arc;

use tokio::sync::mpsc;

pub use config::{render_config, CodexConfig};
pub use connections::{CODEX_SUBSCRIPTION_CONNECTION, CONNECTION_SERVICES, PUBLIC_CODEX_SERVICE};
pub(crate) use home::RESERVED_ENVIRONMENT_NAMES;
pub use home::{
    checkpoint_archive_exclusions, checkpoint_exclusions, render_agent_home, render_launch,
    AGENT_HOME_ROOT, BRIDGE_PROGRAM, SHARED_AUTH_PATH,
};

use crate::hosted::{
    HostedAdapter, HostedAgentOpenSettings, HostedAgentRuntime, HostedBackend, HostedDeployment,
    InMemoryHostedBackend,
};
use crate::{
    wire::v4, AdapterCapabilities, AgentHomePlan, AgentHomeRequest, AgentLaunch, AgentOpenRequest,
    AgentSlot, ConversationChannel, ConversationUpdate, ResourceReading, RuntimeAdoptionRequest,
    RuntimeHandle, RuntimeObservation, RuntimeProvisionRequest, SandboxAdapter, SandboxSpec,
};

mod adapter;

#[cfg(test)]
#[path = "golden_tests.rs"]
mod tests;

#[cfg(test)]
mod attachments_tests;

#[cfg(test)]
mod stale_turn_tests;

#[cfg(test)]
mod termination_tests;
