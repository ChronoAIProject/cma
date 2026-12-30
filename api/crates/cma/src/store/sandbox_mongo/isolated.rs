//! Rebind collection handles onto an isolated driver client epoch while
//! preserving all shared process-local coordination and admission state.
use super::*;
use crate::store;

impl MongoSandboxStore {
    pub(crate) fn with_isolated_client_options(
        mut self,
        options: mongodb::options::ClientOptions,
    ) -> Self {
        self.transaction_quarantine =
            Arc::new(store::transaction_terminal::QuarantineCapacity::with_options(options));
        self
    }

    /// Return a store handle bound to `client` (the active isolated client
    /// epoch) so every collection operation inside a fenced transaction runs
    /// on the exact same `mongodb::Client` as its `ClientSession`, while
    /// sharing all process-local locks, permits, and quarantine state.
    pub(crate) fn with_isolated_client(&self, client: &Client) -> Self {
        let name = self.agents.namespace().db;
        let database = client.database(&name);
        let sandboxes = majority_collection(&database, SANDBOXES);
        let agents = majority_collection(&database, AGENTS);
        let suggestions = majority_collection(&database, "agent_suggestions");
        let mut isolated = self.clone();
        isolated.client = client.clone();
        isolated.core = cma_core_store::CoreStore::new(database.clone());
        isolated.usage_capture = self
            .usage_capture
            .as_ref()
            .map(|capture| capture.with_client(client));
        isolated.segment_logs = store::agent_log_segments::SegmentCollections::new(&database);
        isolated.bindings =
            store::bindings::BindingCollections::handles(&database, self.bindings.safety);
        isolated.checkpoint_objects = self.checkpoint_objects.with_client(client);
        isolated.agent_ownership = self
            .agent_ownership
            .as_ref()
            .map(|ownership| Arc::new(ownership.with_client(client)));
        isolated.suggestion_control = self
            .suggestion_control
            .as_ref()
            .map(|control| control.with_collections(&suggestions, &agents, &sandboxes));
        isolated.released_lanes = self
            .released_lanes
            .as_ref()
            .map(|lanes| lanes.with_database(&database));
        isolated.sandboxes = sandboxes;
        isolated.lifecycle_operations =
            majority_collection(&database, store::agent_lifecycle_operations::COLLECTION);
        isolated.sandbox_sessions = majority_collection(&database, SANDBOX_SESSIONS);
        isolated.workspaces = majority_collection(&database, WORKSPACES);
        isolated.worktrees = majority_collection(&database, WORKTREES);
        isolated.agents = agents;
        isolated.agent_access_tools =
            majority_collection(&database, store::agent_access_tools::COLLECTION);
        isolated.agent_access_requests =
            majority_collection(&database, store::agent_access_requests::COLLECTION);
        isolated.agent_reuse_bindings = majority_collection(&database, AGENT_REUSE_BINDINGS);
        isolated.agent_log = majority_collection(&database, AGENT_LOG);
        isolated.suggestions = suggestions;
        isolated.agent_creation_provenance =
            majority_collection(&database, "agent_creation_provenance");
        isolated.agent_channel_usage = majority_collection(&database, "agent_channel_usage");
        isolated.channel_usage_events = majority_collection(&database, "channel_usage_events");
        isolated.agent_commands = majority_collection(&database, AGENT_COMMANDS);
        isolated.model_budget = majority_collection(&database, store::budget::COLLECTION);
        isolated.budget_settings = majority_collection(&database, "platform_settings");
        isolated.agent_artifacts = majority_collection(&database, AGENT_ARTIFACTS);
        isolated.media_uploads = majority_collection(&database, store::media_uploads::COLLECTION);
        isolated.sandbox_controls = majority_collection(&database, SANDBOX_CONTROLS);
        isolated.command_authorization_audits =
            majority_collection(&database, COMMAND_AUTHORIZATION_AUDITS);
        isolated.agent_command_orders = majority_collection(&database, AGENT_COMMAND_ORDERS);
        isolated.resource_policies = majority_collection(&database, RESOURCE_POLICIES);
        isolated.resource_share_commands = majority_collection(&database, RESOURCE_SHARE_COMMANDS);
        isolated.resource_shares = majority_collection(&database, RESOURCE_SHARES);
        isolated.sandbox_events = majority_collection(&database, SANDBOX_EVENTS);
        isolated.sandbox_usage = majority_collection(&database, store::sandbox_usage::STATES);
        isolated.sandbox_usage_events =
            majority_collection(&database, store::sandbox_usage::EVENTS);
        isolated.sandbox_billing = majority_collection(&database, SANDBOX_BILLING);
        isolated.sandbox_admissions = majority_collection(&database, SANDBOX_ADMISSIONS);
        isolated.checkpoints = majority_collection(&database, CHECKPOINTS);
        isolated.sandbox_profiles = majority_collection(&database, SANDBOX_PROFILES);
        isolated.warm_sandboxes = majority_collection(&database, WARM_SANDBOXES);
        isolated.native_prepared =
            majority_collection(&database, store::native_prepared::COLLECTION);
        isolated
    }
}
