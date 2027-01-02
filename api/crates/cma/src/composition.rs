mod access;
#[cfg(test)]
pub(crate) use access::deliverables;
mod account_deletion;
pub(crate) mod account_erasure;
mod account_notices;
mod credit_standing;
mod account_quota;
pub(crate) mod activity;
mod adapter;
#[cfg(test)]
pub(crate) use adapter::LEGACY_KUBE_FIXTURE;
mod agent_manager;
pub(crate) mod backend_free;
mod binding_diagnostics;
mod bindings;
mod bots;
#[cfg(test)]
pub(crate) use bots::tests::inline_bot_profiles;
mod capacity_recovery;
mod control_plane;
mod creation_outcomes;
mod credentials;
pub(crate) mod desktop;
mod documents;
pub(crate) mod event_routing;
mod guild_events;
mod guild_registrations;
#[cfg(test)]
pub(crate) use guild_registrations::rounds as guild_registration_rounds;
mod guild_runs;
#[cfg(test)]
pub(crate) use guild_runs::rounds as guild_run_rounds;
mod guild_shares;
mod guild_work;
mod legal_consent;
mod media;
mod notifications;
#[cfg(test)]
pub(crate) use notifications::routes::{authenticated_inbox, notification_copy_authority_for_test};
mod observation;
mod outbox;
#[cfg(test)]
pub(crate) use outbox::absent_native_allocation;
mod personal_services;
mod profiles;
mod routes;
mod runtime;
mod runtime_inventory;
mod runtime_quarantine;
mod state;
mod stores;
mod suggestion_control;
mod usage;
mod warm_pool_v2;
use crate::{
    auth::AuthState,
    config::Config,
    profile_policy::profile_route_policy,
    projections::{AdapterAgentHistoryExporter, AdapterSandboxResources, AgentProjectionServices},
    sandbox::{
        runtime_capabilities, LiveAgentRegistry, PlatformTitleEndpoint,
        SandboxLifecycleComposition, SandboxLifecycleDependencies,
    },
    store::{DefaultProfileSpec, MongoStores},
    trigger::{TriggerComposition, TriggerCompositionDependencies},
};
use layer1_public::rest::{self, HierarchyState, ProfilesState};
use layer2_core::{
    sandbox::{AgentContextService, HierarchyReadService, SandboxService, WorkspaceService},
    ActivityService, OperationStore, PlatformSettingsService, UserDirectory,
};
pub(crate) use state::{ControlPlaneComposition, StartupComposition};
use std::sync::Arc;
