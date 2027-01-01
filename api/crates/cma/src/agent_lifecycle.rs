//! Agent Manager's durable inline lifecycle provisioning facade.
//!
//! HTTP admission is intentionally short. It records the complete request in
//! Mongo, returns an operation id, and lets a leased worker drive the
//! user-facing provisioning stages. The record is reclaimed on process restart.

#[path = "agent_lifecycle_submission.rs"]
mod submission;
pub(crate) use submission::payload_digest;
#[cfg(test)]
pub(crate) use submission::{read_operation, replay_case, test_post, ReplayCase};

use async_trait::async_trait;
use cma_sandbox_ops::agent_lifecycle_readiness as readiness;
use cma_sandbox_ops::lifecycle_cancel_driver::{cancel_unallocated, LifecycleCancelError};
pub(crate) use cma_sandbox_ops::lifecycle_diagnostic::preparation_diagnostic;
use cma_sandbox_ops::lifecycle_operation_driver::{
    observe_preparation_failure, resolve_callback_url,
};
use cma_sandbox_ops::lifecycle_parent_wait::{wait_for_parent_workspace, ParentReadinessPort};
use cma_sandbox_ops::lifecycle_receipt_rules::lifecycle_preparation_lookup;
#[cfg(test)]
use layer2_core::sandbox::{AgentLogEntry, AgentLogKind};
use layer2_core::StoreError;

#[cfg(test)]
#[path = "agent_lifecycle_readiness_tests.rs"]
mod readiness_tests;
use cma_sandbox_ops::agent_lifecycle_bootstrap as bootstrap_ops;
use cma_sandbox_ops::lifecycle_provision_rules::{
    lifecycle_canary_profiles, lifecycle_early_bootstrap, CanaryProfiles,
};
use layer1_public::rest::{
    AgentLifecycleCreateReceipt, AgentLifecycleCreateRequest, AgentLifecycleOperationReadError,
    AgentLifecycleOperationReader, AgentLifecycleOperationView, AgentLifecycleProvisioner,
    AgentLifecycleProvisioningError,
};
use layer2_core::bots::{BotOwnerAuthority, BotProfileStore};
use layer2_core::profiles::{
    AgentProfileRevision, AgentProvider, ModelAccess, PrivateProfileCreationService,
    ProfileCapacityBounds, SandboxProfileContent, WorkspaceProfileContent,
};
use layer2_core::profiles::{SandboxProfileRef, WorkspaceProfileRef};
use layer2_core::resource_access::{CallerContext, ResourceOwner};
use layer2_core::sandbox::{
    Agent, AgentOrigin, AgentService, CreateAgent, SandboxService, SandboxServiceError,
    SandboxStatus, WorkspaceService, WorkspaceStatus,
};
use layer2_core::{
    AgentId, Authorization, Caller, Capability, SandboxId, SandboxProfileId, SubjectId,
    WorkspaceId, WorkspaceProfileId,
};
use serde_json::json;
use std::{
    sync::{Arc, OnceLock, Weak},
    time::Duration,
};

use crate::store::{
    CreateResult, LifecycleBehavior, LifecycleInput, LifecycleLease, MongoAgentLifecycleStore,
};

#[path = ""]
pub(crate) mod guidance {
    //! Layer 1 and deployment configuration projections for versioned Agent guidance.
    pub(crate) use cma_sandbox_ops::lifecycle_guidance::{
        admission_instructions, is_prepared_prompt, managed_v2, managed_v3, prepared_revision,
        ManagedInstructionPolicy, GITHUB_API_V1,
    };
    #[cfg(test)]
    pub(crate) use cma_sandbox_ops::lifecycle_guidance::{
        compose_managed, managed_guidance, managed_v4, managed_v5, managed_v6, managed_v7, managed_v8,
        managed_v9, split_managed, BROWSER_RECOVERY_V1, CATALOG_SERVICE_RECOVERY_V1, CLARIFICATION_V1,
        DOCUMENTS_V1, FIRST_PERMISSION_REPORT_V1, GITHUB_PERMISSION_V1, MANUAL_SERVICE_RECOVERY_V1,
        MEMORY_V1, PERMISSION_REMEDIATION_V1, PUBLIC_GITHUB_SOURCE_V1, SESSION_GUIDANCE_V1,
    };
    use cma_sandbox_ops::lifecycle_guidance_admission::{self as admission, InstructionUpdate};
    use layer1_public::rest::{AgentLifecycleCreateRequest, AgentLifecycleProfile};

    /// Mixed-version deployments require every replica to read prepared plans.
    // formal: core — Bind deployment feature flags to the shared prepared admission. | cma_sandbox_ops::lifecycle_guidance_admission::prepared_admission_instructions
    pub(crate) fn prepared_admission_instructions(flags: &crate::config::FeatureFlags) -> &'static str {
        admission::prepared_admission_instructions(
            flags.native_prepared_guidance_alignment_enabled,
            flags.public_github_reads_v1,
            || configured_admission_instructions(flags),
        )
    }

    // formal: core — Forward original deployment flags to the versioned guidance table. | cma_sandbox_ops::lifecycle_guidance::configured_guidance
    pub(crate) fn configured_admission_instructions(
        flags: &crate::config::FeatureFlags,
    ) -> &'static str {
        cma_sandbox_ops::lifecycle_guidance::configured_guidance(
            flags.session_guidance_v4,
            flags.session_guidance_v5,
            flags.session_guidance_v6,
            flags.session_guidance_v7,
            flags.session_guidance_v8,
            flags.computer_recovery_enabled,
            flags.public_github_reads_v1,
        )
    }

    // formal: core — Supply the current profile prompt and install only the shared optional update. | cma_sandbox_ops::lifecycle_guidance_admission::profile_prompt_update
    pub(crate) fn profile_with_instructions(
        mut profile: AgentLifecycleProfile,
        instructions: Option<&str>,
    ) -> AgentLifecycleProfile {
        if let Some(prompt) =
            admission::profile_prompt_update(instructions, profile.system_prompt.as_deref())
        {
            profile.system_prompt = Some(prompt);
        }
        profile
    }

    // formal: core — Apply the original profile routing to the cloned public request. | cma_sandbox_ops::lifecycle_guidance_admission::instruction_update
    pub(super) fn provisioning_request(
        request: &AgentLifecycleCreateRequest,
        instructions: Option<&str>,
    ) -> AgentLifecycleCreateRequest {
        let mut request = request.clone();
        request.profile = match admission::instruction_update(instructions, request.profile.take()) {
            InstructionUpdate::Keep(profile) => profile,
            InstructionUpdate::Existing(instructions, profile) => {
                Some(profile_with_instructions(profile, Some(instructions)))
            }
            InstructionUpdate::New(instructions) => Some(profile_with_instructions(
                AgentLifecycleProfile::default(),
                Some(instructions),
            )),
        };
        request
    }

    #[cfg(test)]
    #[path = "agent_lifecycle_guidance_tests.rs"]
    mod tests;
}
#[path = "agent_lifecycle_profiles.rs"]
mod profiles;
pub(crate) use profiles::inline_profile_key;

mod custody {
    use super::*;
    use crate::agent_manager::shard_router::ShardView;
    use crate::{agent_manager::shard_router::DispatchRouting, store::LifecycleTakeover};
    use cma_sandbox_ops::agent_lifecycle_custody::{
        self as ops, LifecycleCustodyStore, LifecyclePlacement, LifecycleScope, LifecycleTakeoverClaim,
    };
    use cma_sandbox_ops::lifecycle_route_rules::{lifecycle_child_admission, lifecycle_route_member, lifecycle_routing_effect, LifecycleRoutingEffect};
    use layer2_core::StoreError;

    pub(super) struct LifecycleRouting {
        member: String,
        routing: DispatchRouting,
        profiles: Arc<crate::store::MongoProfileStore>,
    }

    impl InlineAgentLifecycle {
        // formal: blocked — Install the original routing once and return the existing wake signal. | OnceLock | lifecycle_custody::takeover_uses_current_placement_and_original_claim
        pub(crate) fn install_lifecycle_routing(
            &self,
            member: &str,
            routing: DispatchRouting,
            profiles: Arc<crate::store::MongoProfileStore>,
        ) -> Result<Arc<tokio::sync::Notify>, String> {
            self.custody
                .set(LifecycleRouting {
                    member: member.to_owned(),
                    routing,
                    profiles,
                })
                .map_err(|_| "Agent lifecycle routing already installed".to_owned())?;
            Ok(Arc::clone(&self.takeover_wake))
        }

        // formal: core — Pass the original installed member and caller data verbatim. | lifecycle_route_rules::lifecycle_route_member
        pub(super) fn lifecycle_member(&self) -> Result<&str, StoreError> {
            let member = self.custody.get().map(|custody| custody.member.as_str());
            #[cfg(test)]
            let fixture = Some("lifecycle-fixture-member");
            #[cfg(not(test))]
            let fixture = None;
            lifecycle_route_member(member, fixture)
                .ok_or_else(|| StoreError::Unavailable("Agent lifecycle routing is unavailable".into()))
        }

        // formal: core — Scope the same profile Store and original lease only when routing is installed. | lifecycle_route_rules::lifecycle_routing_effect
        pub(super) fn lifecycle_profiles(
            &self,
            owner: &SubjectId,
            lease: &LifecycleLease,
        ) -> Arc<PrivateProfileCreationService> {
            match lifecycle_routing_effect(self.custody.get()) {
                LifecycleRoutingEffect::Scoped(custody) => self
                    .profiles
                    .with_store(Arc::new(custody.profiles.for_lifecycle(owner, lease))),
                LifecycleRoutingEffect::Unscoped => Arc::clone(&self.profiles),
            }
        }

        // formal: core — Pass the original installed member and caller data verbatim. | lifecycle_route_rules::lifecycle_child_admission
        pub(super) fn child_admission_token<'a>(&self, lease: &'a LifecycleLease) -> Option<&'a str> {
            lifecycle_child_admission(
                self.custody.get().map(|custody| custody.member.as_str()),
                lease.token.as_str(),
            )
        }

        // formal: core — Read the exact current router scope before each Store attempt. | agent_lifecycle_custody::lost_lifecycle_claims
        pub(super) async fn lost_lifecycle_claims(&self) -> Result<Vec<LifecycleTakeover>, StoreError> {
            ops::lost_lifecycle_claims(self.operations.as_ref(), || {
                self.custody.get().and_then(LifecycleRouting::scope)
            })
            .await
        }

        // formal: blocked — Bind the original Store claim, routing scope and member to takeover. | Router and Store | lifecycle_routing_effect, take_over_lifecycle | lifecycle_custody::takeover_uses_current_placement_and_original_claim
        pub(super) async fn take_over_lifecycle(
            &self,
            claim: &LifecycleTakeover,
        ) -> Result<Option<crate::store::LifecycleRecord>, StoreError> {
            let LifecycleRoutingEffect::Scoped(custody) = lifecycle_routing_effect(self.custody.get()) else {
                return Ok(None);
            };
            ops::take_over_lifecycle(
                self.operations.as_ref(),
                custody.scope(),
                claim,
                &custody.member,
            )
            .await
        }
    }

    impl LifecycleRouting {
        // formal: blocked — Borrow both parts of the original live router snapshot. | Router | lifecycle_custody::takeover_uses_current_placement_and_original_claim
        fn scope(&self) -> Option<LifecycleScope> {
            self.routing
                .lifecycle_scope()
                .map(|(placement, live_members)| LifecycleScope {
                    placement,
                    live_members,
                })
        }
    }

    impl LifecyclePlacement for ShardView {
        // formal: no decision — Borrow the snapshot's exact assigned buckets.
        fn assigned_buckets(&self) -> &[u16] {
            self.my_assigned_buckets()
        }

        // formal: no decision — Reuse the existing rank projection.
        fn is_rank_zero(&self) -> bool {
            ShardView::is_rank_zero(self)
        }
    }

    impl LifecycleTakeoverClaim for LifecycleTakeover {
        // formal: no decision — Borrow the same original claim coordinates.
        fn shard_and_holder(&self) -> (Option<u16>, &str) {
            (self.shard_id, &self.holder)
        }
    }

    #[async_trait::async_trait]
    impl LifecycleCustodyStore for MongoAgentLifecycleStore {
        type Claim = LifecycleTakeover;
        type Record = crate::store::LifecycleRecord;

        // formal: no decision — Forward the exact scoped discovery to MongoDB.
        async fn discover_lost_claims(
            &self,
            live_members: Vec<String>,
            buckets: &[u16],
            include_unsharded: bool,
        ) -> Result<Vec<Self::Claim>, StoreError> {
            MongoAgentLifecycleStore::discover_lost_claims(
                self,
                live_members,
                buckets,
                include_unsharded,
            )
            .await
        }

        // formal: no decision — Forward the original claim and successor to MongoDB.
        async fn take_over_verified_lifecycle(
            &self,
            claim: &Self::Claim,
            successor: &str,
        ) -> Result<Option<Self::Record>, StoreError> {
            MongoAgentLifecycleStore::take_over_verified_lifecycle(self, claim, successor).await
        }
    }
}
mod existing_sandbox {
    //! Add an empty Workspace and Agent to an existing owned Sandbox.
    use super::*;
    use cma_sandbox_ops::existing_sandbox_driver::{
        observe_existing_sandbox, prepare_existing_sandbox as prepare_sandbox, ExistingSandboxError,
        PrepareExistingSandboxError,
    };
    use layer2_core::sandbox::Sandbox;

    impl InlineAgentLifecycle {
        // formal: blocked — Bind the exact authorized parent and original effective credential scopes. | Workspace service | observe_existing_sandbox, lifecycle_inherited_scope | lifecycle_readiness::existing_sandbox_keeps_original_authority_and_workspace
        pub(super) async fn contextual_sandbox(
            &self,
            caller: &Caller,
            actor: Option<&layer2_core::resource_access::ResourceActor>,
            request: &AgentLifecycleCreateRequest,
        ) -> Result<Sandbox, AgentLifecycleProvisioningError> {
            let sandbox = observe_existing_sandbox(
                request.sandbox_id.as_deref(),
                request.machine_included,
                |id| async move {
                    self.workspaces
                        .authorize_lifecycle_sandbox(caller, actor, &SandboxId(id.clone()))
                        .await
                        .map_err(|error| sandbox_context_error(error, &id))
                },
            )
            .await
            .map_err(|error| match error {
                ExistingSandboxError::Missing => {
                    AgentLifecycleProvisioningError::Invalid("sandbox_id is required".into())
                }
                ExistingSandboxError::Refused(error) => error,
                ExistingSandboxError::MachineConflict => AgentLifecycleProvisioningError::Conflict(
                    "Machine Included requires a new Sandbox; existing Sandbox images are immutable"
                        .into(),
                ),
            })?;
            workspace::validate_scopes(request, &sandbox.credential.effective_reaches())?;
            Ok(sandbox)
        }

        // formal: blocked — Bind the original operation, owner, profile and authenticated Workspace callbacks. | MongoDB and Workspace service | prepare_sandbox | lifecycle_readiness::existing_sandbox_preparation_keeps_mark_report_and_child_order
        pub(super) async fn prepare_existing_sandbox(
            &self,
            caller: &Caller,
            input: &mut ProvisionInput,
        ) -> Result<(), AgentLifecycleProvisioningError> {
            let sandbox = self
                .contextual_sandbox(caller, input.actor.as_ref(), &input.request)
                .await?;
            let workspace = prepare_sandbox(
                input.existing_sandbox_id.as_deref(),
                sandbox.id.as_str(),
                || async {
                    self.operations
                        .mark_sandbox(&input.lease, sandbox.id.as_str())
                        .await
                        .map_err(|_| AgentLifecycleProvisioningError::Unavailable)
                },
                |(phase, status, message)| self.progress(&input.lease, phase, status, message),
                || async {
                    // The operation id is generated by the store, not the display name or URL.
                    let name = format!("agent-{}", input.lease.id);
                    let content = WorkspaceProfileContent {
                        location: layer2_core::profiles::WorkspaceLocation::Directory {
                            name: name.clone(),
                        },
                        name,
                        setup_commands: Vec::new(),
                        agent_profiles: Vec::new(),
                    };
                    let profiles = self.lifecycle_profiles(&caller.subject, &input.lease);
                    let revision = profiles
                        .create_workspace_for_owner(
                            &caller.subject,
                            &format!("agent-manager:{}:workspace", input.key),
                            profiles::display_name(&input.request.name, " workspace"),
                            "Empty Agent workspace".into(),
                            content,
                        )
                        .await
                        .map_err(validation::profile_error)?;
                    let workspace = self
                        .workspaces
                        .create_lifecycle_workspace(
                            caller,
                            input.actor.as_ref(),
                            &sandbox.id,
                            &WorkspaceProfileRef::new(revision.profile_id, revision.revision),
                            &input.lease.id,
                            self.child_admission_token(&input.lease),
                        )
                        .await
                        .map_err(|error| sandbox_context_error(error, sandbox.id.as_str()))?;
                    Ok(workspace.id)
                },
                |workspace_id| async move {
                    self.workspaces
                        .read(caller, &workspace_id)
                        .await
                        .map(|current| current.status)
                        .map_err(workspace_error)
                },
            )
            .await
            .map_err(|error| match error {
                PrepareExistingSandboxError::OriginalSandboxChanged => {
                    AgentLifecycleProvisioningError::Conflict(
                        "the recorded Sandbox does not match this request".into(),
                    )
                }
                PrepareExistingSandboxError::Refused(error) => error,
                PrepareExistingSandboxError::WorkspaceFailed => {
                    AgentLifecycleProvisioningError::Conflict(
                        "empty workspace preparation failed".into(),
                    )
                }
                PrepareExistingSandboxError::WorkspaceTimedOut => {
                    AgentLifecycleProvisioningError::Unavailable
                }
            })?;
            input.request.workspace_id = Some(workspace.to_string());
            input.request.sandbox_id = None;
            input.existing_sandbox_id = Some(sandbox.id.to_string());
            Ok(())
        }
    }

    // formal: blocked — Preserve the existing public resolution for the original Sandbox and Workspace errors. | REST error encoding | lifecycle_readiness::existing_sandbox_keeps_original_authority_and_workspace
    fn sandbox_context_error(
        error: layer2_core::sandbox::WorkspaceServiceError,
        id: &str,
    ) -> AgentLifecycleProvisioningError {
        match error {
            layer2_core::sandbox::WorkspaceServiceError::Connection(error) => {
                validation::connection_error(error, json!({"type":"sandbox", "id":id}))
            }
            error => workspace_error(error),
        }
    }
}
mod worker {
    //! Periodic bounded discovery and cancellable, renewable worker claims.
    use super::*;
    use crate::sandbox::lifecycle_diagnostics::{End, Operation};
    use crate::store::{LifecycleRecord, LifecycleTakeover, DISCOVERY_BATCH, HEARTBEAT};
    use cma_sandbox_ops::lifecycle_route_rules::{lifecycle_routing_effect, LifecycleRoutingEffect};
    use cma_sandbox_ops::lifecycle_worker_claim_rules::{
        worker_creation_fence, worker_fresh_sandbox, WorkerCreationFence,
    };
    use cma_sandbox_ops::lifecycle_worker_discovery::run_lifecycle_discovery;
    use cma_sandbox_ops::lifecycle_worker_readiness::{wait_for_worker_agent, WorkerReadyError};
    use cma_sandbox_ops::lifecycle_worker_renewal::run_with_lifecycle_renewal;
    use cma_sandbox_ops::lifecycle_worker_terminal::{
        settle_worker_failure, write_worker_terminal, WorkerFailureWritten,
    };
    use cma_sandbox_ops::lifecycle_worker_terminal_rules::{
        worker_outcome_route, WorkerFailureReceipt, WorkerOutcome, WorkerOutcomeRoute,
    };
    use futures_util::{stream, StreamExt};
    use layer1_public::rest::{creation_outcomes::RefusalCode, AgentLifecycleFailure};
    use layer2_core::sandbox::store::CreationFence;

    pub(super) const PREPARATION_FAILED: &str = "Agent runtime preparation failed";

    #[cfg(test)]
    pub(crate) async fn settle_connected_fixture(
        operations: &MongoAgentLifecycleStore,
        database: &mongodb::Database,
        id: &str,
    ) {
        use layer2_core::sandbox::{FixedSandboxCredentialPrerequisite, SandboxCredentialPrerequisite};
        use mongodb::bson::{doc, DateTime, Document};

        assert!(operations.claim(id).await.unwrap().is_none());
        let owner = SubjectId::new("owner");
        let services = [layer2_core::ServiceId::new("fixture-service")];
        assert!(FixedSandboxCredentialPrerequisite::SetupRequired
            .check_services(&owner, &services)
            .await
            .is_err());
        let rows = database.collection::<Document>("agent_lifecycle_operations");
        assert_eq!(
            rows.update_one(
                doc! { "_id": id, "status": "waiting_for_connection" },
                doc! { "$set": { "retry_at": DateTime::from_millis(0) } },
            )
            .await
            .unwrap()
            .matched_count,
            1
        );
        let claimed = operations.claim_connection_wait(id).await.unwrap().unwrap();
        assert_eq!(claimed.sandbox_id.as_deref(), Some("sbx_replay_fixture"));
        assert!(claimed.connection.is_none());
        assert!(operations
            .claim_connection_wait(id)
            .await
            .unwrap()
            .is_none());
        FixedSandboxCredentialPrerequisite::Ready
            .check_services(&owner, &services)
            .await
            .unwrap();
        operations
            .succeed(&claimed.lease().unwrap(), "fixture-agent")
            .await
            .unwrap();
    }

    impl InlineAgentLifecycle {
        // formal: blocked — Select original fenced or operation-only receipt before performing the matching writer. | MongoDB | write_worker_terminal | lifecycle_readiness::worker_terminal_effects_keep_cleanup_quota_and_receipt_order
        async fn record_terminal_failure(
            &self,
            owner: &SubjectId,
            lease: &LifecycleLease,
            fence: Option<&CreationFence>,
            message: &str,
            failure: Option<AgentLifecycleFailure>,
            code: RefusalCode,
        ) -> Result<(), layer2_core::StoreError> {
            write_worker_terminal(
                fence,
                code == RefusalCode::SandboxLimitReached,
                || self.operations.creation_terminal_settlement_enabled(),
                |fence| {
                    self.operations.fail_fenced_creation(
                        owner,
                        lease,
                        fence,
                        message,
                        failure.clone(),
                        code,
                    )
                },
                || {
                    self.operations
                        .fail_with_metadata(lease, message, failure.clone(), code)
                },
            )
            .await
        }

        // formal: no decision — Clone the same lifecycle task scope.
        pub(crate) fn drain_handle(&self) -> LifecycleDrain {
            self.tasks.clone()
        }

        #[cfg(test)]
        pub(crate) async fn wait_for_fixture_worker(&self) {
            self.fixture_worker_finished.notified().await;
        }

        // formal: blocked — Spawn the original task, bounded takeover queue and semaphore receiver. | Tokio tasks and channel | lifecycle_readiness::worker_discovery_keeps_membership_and_pending_scan_order
        pub(crate) fn resume_pending(self: &Arc<Self>) {
            let weak = Arc::downgrade(self);
            let wake = Arc::clone(&self.creation_wake);
            let takeover_wake = Arc::clone(&self.takeover_wake);
            if !self.tasks.spawn(async move {
                let (send, receive) = tokio::sync::mpsc::channel(DISCOVERY_BATCH);
                let recover = stream::unfold(receive, |mut queue| async move {
                    queue.recv().await.map(|claim| (claim, queue))
                })
                .for_each_concurrent(DISCOVERY_BATCH, |claim: LifecycleTakeover| {
                    let weak = weak.clone();
                    async move {
                        let Some(this) = weak.upgrade() else { return };
                        // These workers wait in semaphore order. A full local queue
                        // cannot discard proof of a terminated holder.
                        let Ok(_slot) = this.worker_slots.clone().acquire_owned().await else {
                            return;
                        };
                        this.report_worker(&claim.id, false, Some(&claim)).await;
                    }
                });
                let discover = Self::discover_pending(weak.clone(), wake, takeover_wake, send);
                tokio::join!(recover, discover);
            }) {
                tracing::debug!("lifecycle discovery admission closed or locally full");
            }
        }

        // formal: blocked — Keep exact recovery and pending Store observations inside the original discovery wake schedule. | Store and queue | run_lifecycle_discovery | lifecycle_readiness::worker_discovery_keeps_membership_and_pending_scan_order
        async fn discover_pending(
            weak: Weak<Self>,
            wake: Arc<tokio::sync::Notify>,
            takeover_wake: Arc<tokio::sync::Notify>,
            send: tokio::sync::mpsc::Sender<LifecycleTakeover>,
        ) {
            run_lifecycle_discovery(
                || weak.upgrade(),
                &wake,
                &takeover_wake,
                |this| {
                    let send = &send;
                    async move {
                        match this.lost_lifecycle_claims().await {
                            Ok(claims) => {
                                for claim in claims {
                                    if send.send(claim).await.is_err() {
                                        return false;
                                    }
                                }
                            }
                            Err(error) => tracing::error!(%error, "Cannot discover Agent lifecycle takeover candidates"),
                        }
                        true
                    }
                },
                |this| async move {
                match this.operations.pending().await {
                    Ok(ids) => {
                        for id in ids {
                            this.spawn_worker(id);
                        }
                    }
                    Err(error) => {
                        tracing::error!(error = %error, "cannot discover Agent lifecycle operations")
                    }
                }
                match this.operations.pending_connection_waits().await {
                    Ok(ids) => {
                        for id in ids {
                            this.spawn_claimed_worker(id, true);
                        }
                    }
                    Err(error) => tracing::error!(%error, "cannot discover connection waits"),
                }
                },
            ).await;
        }

        // formal: blocked — Read the original authenticated Agent with the same readiness timeout. | Agent service | wait_for_worker_agent | lifecycle_readiness::worker_ready_wait_preserves_failure_timeout_and_original_status
        pub(super) async fn wait_for_agent_ready(
            &self,
            caller: &Caller,
            id: &AgentId,
        ) -> Result<(), AgentLifecycleProvisioningError> {
            wait_for_worker_agent(|| async {
                self.agents
                    .read(caller, id)
                    .await
                    .map(|agent| agent.status)
                    .map_err(agent_error)
            })
            .await
            .map_err(|error| match error {
                WorkerReadyError::Refused(error) => error,
                WorkerReadyError::PreparationFailed => {
                    AgentLifecycleProvisioningError::Conflict(PREPARATION_FAILED.into())
                }
                WorkerReadyError::TimedOut => AgentLifecycleProvisioningError::Unavailable,
            })
        }

        // formal: no decision — Forward ordinary admission to the existing worker slot.
        pub(super) fn spawn_worker(&self, operation_id: String) {
            self.spawn_claimed_worker(operation_id, false);
        }

        // formal: blocked — Acquire the original weak receiver and owned slot before spawning work. | Tokio task, Weak and semaphore | lifecycle_tasks::two_hundred_callers_share_one_bounded_task_set
        fn spawn_claimed_worker(&self, operation_id: String, connection_wait: bool) {
            let Some(this) = self.self_ref.get().and_then(Weak::upgrade) else {
                return;
            };
            let Ok(slot) = this.worker_slots.clone().try_acquire_owned() else {
                return;
            };
            if !self.tasks.spawn(async move {
                {
                    let _slot = slot;
                    this.report_worker(&operation_id, connection_wait, None)
                        .await;
                }
                #[cfg(test)]
                this.fixture_worker_finished.notify_one();
            }) {
                tracing::debug!("lifecycle worker deferred; durable operation remains discoverable");
            }
        }

        // formal: blocked — Report the original driver refusal to tracing. | original worker and tracing | lifecycle_readiness::worker_discovery_keeps_membership_and_pending_scan_order
        async fn report_worker(
            &self,
            operation_id: &str,
            connection_wait: bool,
            takeover: Option<&LifecycleTakeover>,
        ) {
            if let Err(error) = self
                .run_claimed(operation_id, connection_wait, takeover)
                .await
            {
                tracing::error!(operation = %operation_id, error = %error,
                    "Agent lifecycle worker lost storage or claim; discovery will retry");
            }
        }

        #[cfg(test)]
        pub(super) async fn run_worker(
            &self,
            operation_id: &str,
        ) -> Result<(), layer2_core::StoreError> {
            self.run_claimed(operation_id, false, None).await
        }

        #[cfg(test)]
        pub(super) async fn recheck_connection(
            &self,
            operation_id: &str,
        ) -> Result<(), layer2_core::StoreError> {
            // The worker rechecks repository and Sandbox connection authority
            // through the normal preparation path before allocating anything.
            self.run_claimed(operation_id, true, None).await
        }

        // formal: blocked — Bind the original claimed record through current-member or takeover lookup before running it. | MongoDB | lifecycle_routing_effect | lifecycle_custody::takeover_uses_current_placement_and_original_claim
        async fn run_claimed(
            &self,
            operation_id: &str,
            connection_wait: bool,
            takeover: Option<&LifecycleTakeover>,
        ) -> Result<(), layer2_core::StoreError> {
            let record = match lifecycle_routing_effect(takeover) {
                LifecycleRoutingEffect::Scoped(previous) => self.take_over_lifecycle(previous).await?,
                LifecycleRoutingEffect::Unscoped => {
                    self.operations
                        .claim_for_member(operation_id, self.lifecycle_member()?, connection_wait)
                        .await?
                }
            };
            match record {
                Some(record) => self.run_owned_lifecycle(record).await,
                None => Ok(()),
            }
        }

        // formal: blocked — Bind the original owner, durable lease, task and disposition to the Store. | MongoDB, renewal, and diagnostic effects | worker_creation_fence, worker_fresh_sandbox, worker_outcome_route, settle_worker_failure | lifecycle_readiness::worker_terminal_effects_keep_cleanup_quota_and_receipt_order
        async fn run_owned_lifecycle(
            &self,
            record: LifecycleRecord,
        ) -> Result<(), layer2_core::StoreError> {
            let lease = record.lease()?;
            let diagnostics = Operation::agent(&record, lease.diagnostic_fence());
            diagnostics.claimed();
            let creation_fence = record.creation_fence.clone().map(|mut fence| {
                fence.lifecycle_lease = Some((lease.id.clone(), lease.token.clone()));
                fence
            });
            let creation_fence = match worker_creation_fence(
                layer1_public::rest::creation_outcomes::is_covered_key(&record.key),
                creation_fence,
            ) {
                WorkerCreationFence::Legacy => None,
                WorkerCreationFence::CheckEpoch(fence) => {
                    if !self.operations.supports_creation(&fence) {
                        return Err(layer2_core::StoreError::Unavailable(
                            "lifecycle creation epoch is unsupported".into(),
                        ));
                    }
                    Some(fence)
                }
                WorkerCreationFence::Malformed => {
                    return Err(layer2_core::StoreError::Malformed(
                        "lifecycle creation fence is missing or unsupported".into(),
                    ));
                }
            };
            let attempts = record.attempts;
            let canary_profiles = match record.verify_canary_worker() {
                Ok(profiles) => profiles,
                Err(error) => {
                    self.record_terminal_failure(
                        &SubjectId::new(record.owner),
                        &lease,
                        creation_fence.as_ref(),
                        &error.to_string(),
                        None,
                        RefusalCode::CreationFailed,
                    )
                    .await?;
                    diagnostics.finished(End::Failed);
                    return Ok(());
                }
            };
            let quota_refusals = record.sandbox_quota_refusals;
            let fresh_sandbox = worker_fresh_sandbox(
                record.input.request.sandbox_id.is_some(),
                record.input.request.workspace_id.is_some(),
                record.sandbox_id.is_some(),
                record.agent_id.is_some(),
                canary_profiles.is_some(),
            );
            let capacity = record.input.captured_capacity(self.bounds);
            let limits = record.input.captured_limits();
            let first_message = validation::admitted_first_message(&record.input);
            let request = guidance::provisioning_request(
                &record.input.request,
                record.input.managed_agent_instructions.as_deref(),
            );
            let caller = Caller::new(
                SubjectId::new(record.owner),
                Authorization::new(record.input.capabilities),
            );
            let work = async {
                let mut input = ProvisionInput {
                    creation_fence: creation_fence.clone(),
                    behavior: record.input.behavior,
                    first_message,
                    request,
                    runtime_image: record.input.resolved_image,
                    capacity,
                    limits,
                    sandbox_availability: record.input.sandbox_availability,
                    key: record.key,
                    lease: lease.clone(),
                    existing_sandbox_id: record.sandbox_id,
                    existing_agent_id: record.agent_id,
                    actor: record.input.actor,
                    canary_profiles,
                    repository_access_pin: record.repository_access_pin,
                };
                self.preflight_repository(
                    &caller,
                    &mut input,
                    record.repository_commit.as_deref(),
                    record.public_repository.as_ref(),
                )
                .await?;
                self.provision(&caller, input).await
            };
            // Confirm the returned claim before the worker begins. Once it is
            // running, renewal and provisioning must both make progress while a
            // child transaction holds the outer claim row.
            let outcome = run_with_lifecycle_renewal(
                HEARTBEAT,
                || self.operations.renew(&lease),
                || layer2_core::StoreError::Unavailable("lifecycle lease renewal timed out".into()),
                work,
            )
            .await?;
            let outcome = match outcome {
                Ok(agent) => WorkerOutcome::Provisioned(agent),
                Err(AgentLifecycleProvisioningError::Unavailable) => WorkerOutcome::Unavailable,
                Err(AgentLifecycleProvisioningError::ConnectionRequired {
                    services,
                    connection_target,
                }) => WorkerOutcome::Connection((services, connection_target)),
                Err(AgentLifecycleProvisioningError::RepositoryAccessRequired {
                    connection_target,
                    reason,
                    repair,
                }) => WorkerOutcome::Repository((connection_target, reason, repair)),
                Err(error) => WorkerOutcome::Terminal(error),
            };
            match worker_outcome_route(outcome) {
                WorkerOutcomeRoute::Succeed(agent_id) => {
                    self.operations.succeed(&lease, &agent_id).await?;
                    diagnostics.finished(End::Succeeded);
                    Ok(())
                }
                WorkerOutcomeRoute::Retry => self.operations.retry(&lease, attempts).await,
                WorkerOutcomeRoute::WaitForConnection((services, connection_target)) => {
                    self.operations
                        .wait_for_connection(&lease, services, connection_target, None)
                        .await
                }
                WorkerOutcomeRoute::WaitForRepository((connection_target, reason, repair)) => {
                    self.operations
                        .wait_for_repository_access(
                            &lease,
                            connection_target,
                            reason,
                            repair.map(|detail| *detail),
                        )
                        .await
                }
                WorkerOutcomeRoute::SettleFailure(error) => {
                    let detail = match &error {
                        AgentLifecycleProvisioningError::Conflict(detail) => Some(detail.as_str()),
                        _ => None,
                    };
                    let quota = match &error {
                        AgentLifecycleProvisioningError::SandboxLimitReached {
                            limit,
                            live,
                            quota_usage,
                        } => Some((*limit, *live, *quota_usage)),
                        _ => None,
                    };
                    let settled = settle_worker_failure(
                        (detail, PREPARATION_FAILED, self.native_prepared.as_ref()),
                        (fresh_sandbox, quota),
                        |store| {
                            let message = error.to_string();
                            let owner = &caller.subject;
                            let lease = &lease;
                            async move { store.retire_failed_bootstrap(owner, lease, &message).await }
                        },
                        || self.operations.retry_sandbox_quota(&lease, quota_refusals),
                        || {
                            self.failure_metadata_enabled
                                .get()
                                .copied()
                                .unwrap_or(false)
                        },
                        |receipt| {
                            let (failure, code) = match receipt {
                                WorkerFailureReceipt::Quota(evidence) => (
                                    evidence.map(|(limit, live, quota_usage)| {
                                        AgentLifecycleFailure::SandboxLimitReached {
                                            limit,
                                            live,
                                            quota_usage,
                                        }
                                    }),
                                    RefusalCode::SandboxLimitReached,
                                ),
                                WorkerFailureReceipt::Ordinary => (None, RefusalCode::CreationFailed),
                            };
                            let message = error.to_string();
                            let owner = &caller.subject;
                            let lease = &lease;
                            let fence = creation_fence.as_ref();
                            async move {
                                self.record_terminal_failure(
                                    owner, lease, fence, &message, failure, code,
                                )
                                .await
                            }
                        },
                    )
                    .await?;
                    match settled {
                        WorkerFailureWritten::Terminal => diagnostics.finished(End::Failed),
                        WorkerFailureWritten::Requeued => {}
                    }
                    Ok(())
                }
            }
        }
    }

    #[cfg(test)]
    impl InlineAgentLifecycle {
        pub(super) async fn resume_fixture_worker(
            &self,
            owner: &SubjectId,
            pending_id: &str,
        ) -> crate::store::LifecycleRecord {
            let progress = async {
                loop {
                    let row = self
                        .operations
                        .read_for_owner(owner, pending_id)
                        .await
                        .unwrap()
                        .unwrap();
                    if row.agent_id.is_some() {
                        break row;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            };
            tokio::select! {
                result = self.recheck_connection(pending_id) => panic!("worker exited before binding its Agent: {result:?}"),
                row = tokio::time::timeout(Duration::from_secs(10), progress) => row.unwrap(),
            }
        }
    }
}
pub(crate) use cma_sandbox_ops::agent_lifecycle_tasks::{
    DrainTimeout as LifecycleDrainTimeout, TaskScope as LifecycleDrain,
};
#[cfg(test)]
#[path = "agent_lifecycle_tasks_tests.rs"]
mod task_tests;
#[cfg(test)]
pub(crate) use worker::settle_connected_fixture;
#[path = ""]
mod workspace {
    //! Contextual creation retains the selected Workspace and its Sandbox key scope.
    use super::*;
    use cma_sandbox_ops::existing_sandbox_driver::{observe_existing_sandbox, ExistingSandboxError};
    use cma_sandbox_ops::existing_workspace_agent_driver::{
        provision_existing_workspace_agent, ExistingWorkspaceAgentError,
    };
    use cma_sandbox_ops::existing_workspace_agent_rules::{
        workspace_failure_route, WorkspaceFailureRoute, WorkspaceServiceFailure,
    };
    use cma_sandbox_ops::lifecycle_provision_rules::lifecycle_inherited_scope;
    use layer2_core::sandbox::{Sandbox, Workspace};
    use layer2_core::WorkspaceId;

    impl InlineAgentLifecycle {
        // formal: core — Forward the original caller, actor and profile behavior to the actual authorization. | existing_sandbox_driver::observe_existing_sandbox
        pub(super) async fn contextual_workspace(
            &self,
            caller: &Caller,
            actor: Option<&layer2_core::resource_access::ResourceActor>,
            request: &AgentLifecycleCreateRequest,
        ) -> Result<(Workspace, Sandbox), AgentLifecycleProvisioningError> {
            self.contextual_workspace_for(caller, actor, request, LifecycleBehavior::PromptRepository)
                .await
        }

        // formal: blocked — Read the original Workspace and Sandbox under actor-aware authorization before checking the exact inherited scopes. | Agent service | observe_existing_sandbox, lifecycle_inherited_scope | lifecycle_readiness::existing_workspace_keeps_original_agent_path_and_order
        async fn contextual_workspace_for(
            &self,
            caller: &Caller,
            actor: Option<&layer2_core::resource_access::ResourceActor>,
            request: &AgentLifecycleCreateRequest,
            behavior: LifecycleBehavior,
        ) -> Result<(Workspace, Sandbox), AgentLifecycleProvisioningError> {
            let (workspace, sandbox) = observe_existing_sandbox(
                request.workspace_id.as_deref(),
                request.machine_included,
                |id| async move {
                    self.agents
                        .authorize_lifecycle_workspace(caller, actor, &WorkspaceId(id.clone()))
                        .await
                        .map_err(|error| contextual_error(error, &id))
                },
            )
            .await
            .map_err(|error| match error {
                ExistingSandboxError::Missing => {
                    AgentLifecycleProvisioningError::Invalid("workspace_id is required".into())
                }
                ExistingSandboxError::Refused(error) => error,
                ExistingSandboxError::MachineConflict => AgentLifecycleProvisioningError::Conflict(
                    "Machine Included requires a new Sandbox; existing Sandbox images are immutable"
                        .into(),
                ),
            })?;
            validate_scopes_for(request, &sandbox.credential.effective_reaches(), behavior)?;
            Ok((workspace, sandbox))
        }

        // formal: blocked — Bind original authenticated and fenced Agent effects and preserve the recorded lineage. | Agent service and MongoDB | provision_existing_workspace_agent, validate_recorded_agent | lifecycle_readiness::existing_workspace_keeps_original_agent_path_and_order
        pub(super) async fn provision_in_workspace(
            &self,
            caller: &Caller,
            input: &ProvisionInput,
        ) -> Result<String, AgentLifecycleProvisioningError> {
            // Repeat authorization after every restart, before profile mutation.
            let (workspace, sandbox) = self
                .contextual_workspace_for(caller, input.actor.as_ref(), &input.request, input.behavior)
                .await?;
            let agent_id = provision_existing_workspace_agent(
                (input.existing_sandbox_id.as_deref(), sandbox.id.as_str()),
                input.existing_agent_id.as_deref(),
                || async {
                    self.operations
                        .mark_sandbox(&input.lease, sandbox.id.as_str())
                        .await
                        .map_err(|_| AgentLifecycleProvisioningError::Unavailable)
                },
                |(phase, status, message)| self.progress(&input.lease, phase, status, message),
                |id| {
                    let (sandbox_id, workspace_id) = (&sandbox.id, &workspace.id);
                    async move {
                        let agent = self.agents.read(caller, &id).await.map_err(agent_error)?;
                        validate_recorded_agent(&agent, sandbox_id, workspace_id, &input.lease.id)?;
                        Ok(agent.id)
                    }
                },
                (
                    || async {
                        let profile = validation::agent_content_for(
                            &input.request.profile.clone().unwrap_or_default(),
                            input.behavior,
                        )?;
                        let profiles = self.lifecycle_profiles(&caller.subject, &input.lease);
                        let revision = profiles
                            .create_agent_for_owner(
                                &caller.subject,
                                &format!("agent-manager:{}:agent", input.key),
                                input.request.name.clone(),
                                "Inline Agent Manager configuration".into(),
                                profile,
                            )
                            .await
                            .map_err(validation::profile_error)?;
                        // AgentService checks current ownership/readiness again and its
                        // transactional admission preserves one Agent/worktree per origin.
                        let agent = self
                            .agents
                            .create_lifecycle_agent(
                                caller,
                                input.actor.as_ref(),
                                &workspace.id,
                                CreateAgent {
                                    profile: layer2_core::profiles::AgentProfileRef::new(
                                        revision.profile_id,
                                        revision.revision,
                                    ),
                                    title: validation::initial_title(&input.request),
                                    first_message: input.first_message.clone(),
                                    origin: AgentOrigin::Lifecycle {
                                        operation_id: input.lease.id.clone(),
                                    },
                                },
                                layer2_core::sandbox::FirstMessagePreparation {
                                    purpose: validation::first_message_purpose(&input.request),
                                    desktop: input.request.desktop,
                                },
                                self.child_admission_token(&input.lease),
                            )
                            .await
                            .map_err(|error| contextual_error(error, workspace.id.as_str()))?;
                        Ok(agent.id)
                    },
                    |id| async move {
                        self.operations
                            .mark_agent(&input.lease, id.as_str())
                            .await
                            .map_err(|_| AgentLifecycleProvisioningError::Unavailable)
                    },
                ),
                |id| async move {
                    self.wait_for_prepared_agent(caller, &id, &input.lease, input.request.desktop)
                        .await
                },
            )
            .await
            .map_err(|error| match error {
                ExistingWorkspaceAgentError::OriginalSandboxChanged => {
                    AgentLifecycleProvisioningError::Conflict(
                        "the selected workspace changed its Sandbox".into(),
                    )
                }
                ExistingWorkspaceAgentError::Refused(error) => error,
            })?;
            Ok(agent_id.to_string())
        }
    }

    // formal: blocked — Translate the original contextual Workspace and Agent result into its public disposition. | Agent service and REST | workspace_failure_route | lifecycle_readiness::contextual_workspace_failure_keeps_original_error
    fn contextual_error(
        error: layer2_core::sandbox::AgentServiceError,
        workspace: &str,
    ) -> AgentLifecycleProvisioningError {
        use layer2_core::sandbox::AgentServiceError as Error;
        let evidence = match error {
            Error::WorkspaceNotFound => WorkspaceServiceFailure::MissingWorkspace,
            Error::NotFound => WorkspaceServiceFailure::MissingAgent,
            Error::WorkspaceNotReady => WorkspaceServiceFailure::WorkspaceNotReady(error),
            Error::SandboxNotReady => WorkspaceServiceFailure::SandboxNotReady(error),
            Error::LimitReached { .. } => WorkspaceServiceFailure::LimitReached(error),
            Error::Connection(error) => WorkspaceServiceFailure::Connection(error),
            error @ (Error::Forbidden
            | Error::ProfileNotFound
            | Error::CapabilityUnsupported { .. }
            | Error::RestartRuntimeUnsupported
            | Error::RestartTurnUnsettled
            | Error::CreationConflict
            | Error::StatusConflict { .. }
            | Error::WorkConflict { .. }
            | Error::StopReasonConflict
            | Error::ControlConflict
            | Error::WorktreeRecoveryConflict
            | Error::LogCapacityExceeded
            | Error::Budget(_)
            | Error::AdmissionPaused
            | Error::ModelFundingUnsupported
            | Error::InvalidRequest(_)
            | Error::Corrupt(_)
            | Error::Unavailable(_)) => WorkspaceServiceFailure::Other(error),
        };
        match workspace_failure_route(evidence) {
            WorkspaceFailureRoute::Forbidden => AgentLifecycleProvisioningError::Forbidden,
            WorkspaceFailureRoute::Conflict(error) => {
                AgentLifecycleProvisioningError::Conflict(error.to_string())
            }
            WorkspaceFailureRoute::Connect(error) => {
                validation::connection_error(error, json!({"type":"workspace","id":workspace}))
            }
            WorkspaceFailureRoute::Delegate(error) => agent_error(error),
        }
    }

    // formal: core — Bind the original prompt-repository behavior and consumed inherited set. | lifecycle_provision_rules::lifecycle_inherited_scope
    pub(super) fn validate_scopes(
        request: &AgentLifecycleCreateRequest,
        inherited: &[layer2_core::ServiceId],
    ) -> Result<(), AgentLifecycleProvisioningError> {
        validate_scopes_for(request, inherited, LifecycleBehavior::PromptRepository)
    }

    // formal: blocked — Decode only the same supplied profile data and compare its entire effective service set. | REST request types | lifecycle_inherited_scope | lifecycle_readiness::existing_workspace_keeps_original_agent_path_and_order
    fn validate_scopes_for(
        request: &AgentLifecycleCreateRequest,
        inherited: &[layer2_core::ServiceId],
        behavior: LifecycleBehavior,
    ) -> Result<(), AgentLifecycleProvisioningError> {
        let requested = validation::services_for(
            &request.profile.clone().unwrap_or_default().permissions,
            behavior,
        )?;
        let requested: Vec<_> = requested
            .iter()
            .map(layer2_core::ServiceId::as_str)
            .collect();
        let inherited: Vec<_> = inherited
            .iter()
            .map(layer2_core::ServiceId::as_str)
            .collect();
        if !lifecycle_inherited_scope(&requested, &inherited) {
            return Err(AgentLifecycleProvisioningError::Invalid("an Agent in an existing Workspace inherits its Sandbox key scope; additional services require updating that Sandbox first".into()));
        }
        Ok(())
    }

    #[cfg(test)]
    #[path = "agent_lifecycle_workspace_tests.rs"]
    pub(super) mod tests;
}

#[cfg(test)]
pub(crate) use workspace::tests::fixture::{
    creation_test_router, reserve_phase_c_workspace_for_test,
};

#[path = "agent_lifecycle_admission.rs"]
mod admission;
mod desktop {
    use super::*;
    use cma_sandbox_ops::desktop_prepared_driver::prepare_desktop_agent;
    use cma_sandbox_ops::desktop_prepared_rules::{
        desktop_agent_ready, desktop_image_admission, desktop_parent, desktop_pool,
        desktop_probe_image, DesktopImageAdmission, DesktopProbe,
    };
    use cma_sandbox_ops::lifecycle_authority_rules as lifecycle_rules;
    use cma_sandbox_ops::lifecycle_authority_rules::ContextualParent;
    use cma_sandbox_ops::lifecycle_provision_rules::{DesktopImageChoice, LifecyclePool};
    use layer2_core::sandbox::desktop_creation::{DesktopAvailability, DesktopCapability};

    // formal: core — Delegate to exact completed Agent readiness with original Domain liveness. | desktop_prepared_rules::desktop_agent_ready
    pub(super) fn agent_status_ready(status: layer2_core::sandbox::AgentStatus) -> bool {
        desktop_agent_ready(status)
    }

    impl InlineAgentLifecycle {
        // formal: blocked — Read the original lane only after selecting it from the complete request. | MongoDB | desktop_pool | lifecycle_readiness::desktop_parent_image_and_pool_keep_original_evidence
        pub(super) async fn selected_pool(
            &self,
            request: &AgentLifecycleCreateRequest,
        ) -> Result<
            Option<crate::store::warm_pools_v2::selection::SelectedPool>,
            AgentLifecycleProvisioningError,
        > {
            use layer2_core::warm_pool::WarmPoolLane;
            let lane = match desktop_pool(
                request.workspace_id.as_deref(),
                request.sandbox_id.as_deref(),
                request.machine_included,
            ) {
                LifecyclePool::Existing => return Ok(None),
                LifecyclePool::Agent => WarmPoolLane::Agent,
                LifecyclePool::Machine => WarmPoolLane::Machine,
            };
            crate::store::warm_pools_v2::selection::read(&self.operations.database(), lane)
                .await
                .map_err(|_| AgentLifecycleProvisioningError::Unavailable)
        }

        // formal: blocked — Bind original caller, authorized parent and warm-pool read to Desktop observation. | Agent and Sandbox services | lifecycle_creation_granted, desktop_pool, desktop_parent | lifecycle_readiness::desktop_parent_image_and_pool_keep_original_evidence
        pub(super) async fn read_desktop_capability(
            &self,
            caller: &Caller,
            context: Option<&CallerContext>,
            scope: layer1_public::rest::DesktopCreationScope,
        ) -> Result<DesktopCapability, AgentLifecycleProvisioningError> {
            self.authority(caller, context)?;
            if !lifecycle_rules::lifecycle_creation_granted(
                caller.authorization.allows(Capability::UseOwnSandboxes),
                caller.authorization.allows(Capability::CreateSandbox),
                scope.workspace_id.is_some(),
                scope.sandbox_id.is_some(),
            ) {
                return Err(AgentLifecycleProvisioningError::Forbidden);
            }
            let request = AgentLifecycleCreateRequest {
                name: "Desktop capability".into(),
                title_mode: None,
                initial_message: None,
                template: None,
                desktop: true,
                machine_included: false,
                workspace_id: scope.workspace_id,
                sandbox_id: scope.sandbox_id,
                image: None,
                repository: None,
                profile: None,
            };
            validate_request(&request)?;
            let selected = self.selected_pool(&request).await?;
            self.inspect_desktop(
                caller,
                context,
                &request,
                selected.as_ref().map(|p| p.image.as_str()),
                selected.as_ref().map_or(self.capacity, |p| p.capacity),
            )
            .await
        }

        // formal: blocked — Observe Desktop capability only for a Desktop request, then preserve the exact image route and original evidence. | Desktop service | desktop_image_admission, desktop_probe_image | lifecycle_readiness::desktop_parent_image_and_pool_keep_original_evidence
        pub(super) async fn resolve_desktop_image(
            &self,
            caller: &Caller,
            context: Option<&CallerContext>,
            request: &AgentLifecycleCreateRequest,
            resolved_image: Option<String>,
            capacity: layer3_adapter::SandboxCapacity,
        ) -> Result<Option<String>, AgentLifecycleProvisioningError> {
            let resolved_image = match desktop_image_admission(request.desktop, resolved_image) {
                DesktopImageAdmission::Keep(image) => return Ok(image),
                DesktopImageAdmission::Inspect(image) => image,
            };
            let capability = self
                .inspect_desktop(
                    caller,
                    context,
                    request,
                    resolved_image.as_deref(),
                    capacity,
                )
                .await?;
            let probe = match capability.state {
                DesktopAvailability::Available => DesktopProbe::Available,
                DesktopAvailability::Unsupported => DesktopProbe::Unsupported,
                DesktopAvailability::TemporarilyUnavailable => DesktopProbe::TemporarilyUnavailable,
            };
            match desktop_probe_image(
                probe,
                request.workspace_id.as_deref(),
                request.sandbox_id.as_deref(),
            ) {
                DesktopImageChoice::Unavailable => Err(AgentLifecycleProvisioningError::Unavailable),
                DesktopImageChoice::Unsupported => Err(
                    AgentLifecycleProvisioningError::DesktopUnsupported(capability.reason),
                ),
                DesktopImageChoice::CapabilityImage => Ok(capability.runtime_image),
                DesktopImageChoice::RetainedImage => Ok(resolved_image),
            }
        }

        // formal: blocked — Authorize the exact selected parent before observing Desktop capability. | authenticated parent and Desktop service | desktop_parent | lifecycle_readiness::desktop_parent_image_and_pool_keep_original_evidence
        pub(super) async fn inspect_desktop(
            &self,
            caller: &Caller,
            context: Option<&CallerContext>,
            request: &AgentLifecycleCreateRequest,
            image: Option<&str>,
            capacity: layer3_adapter::SandboxCapacity,
        ) -> Result<DesktopCapability, AgentLifecycleProvisioningError> {
            let actor = context.map(|value| &value.actor);
            let parent = match desktop_parent(
                request.workspace_id.as_deref(),
                request.sandbox_id.as_deref(),
            ) {
                ContextualParent::Workspace(_) => {
                    Some(self.contextual_workspace(caller, actor, request).await?.1)
                }
                ContextualParent::Sandbox(_) => {
                    Some(self.contextual_sandbox(caller, actor, request).await?)
                }
                ContextualParent::NoParent => None,
                ContextualParent::Forbidden => return Err(AgentLifecycleProvisioningError::Forbidden),
            };
            match &self.desktop {
                Some(service) => Ok(service.capability(image, capacity, parent.as_ref()).await),
                None => Ok(DesktopCapability::unavailable(
                    "This deployment has no verified desktop runtime.",
                )),
            }
        }

        // formal: core — Use the original Agent, lease and Desktop flag for an unfinished preparation. | desktop_prepared_driver::prepare_desktop_agent
        pub(super) async fn wait_for_prepared_agent(
            &self,
            caller: &Caller,
            agent: &AgentId,
            lease: &LifecycleLease,
            desktop: bool,
        ) -> Result<(), AgentLifecycleProvisioningError> {
            self.wait_for_prepared_agent_status(caller, agent, lease, desktop, false)
                .await
        }

        // formal: blocked — Bind the original Agent and lease to the preparation writer and ready wait. | MongoDB and Agent service | prepare_desktop_agent | lifecycle_readiness::desktop_preparation_keeps_the_original_effects
        pub(super) async fn wait_for_prepared_agent_status(
            &self,
            caller: &Caller,
            agent: &AgentId,
            lease: &LifecycleLease,
            desktop: bool,
            already_ready: bool,
        ) -> Result<(), AgentLifecycleProvisioningError> {
            prepare_desktop_agent(
                already_ready,
                desktop,
                |first, second| self.progress_pair(lease, first, second),
                |(phase, status, message)| self.progress(lease, phase, status, message),
                || self.wait_for_agent_ready(caller, agent),
            )
            .await
        }
    }
}
mod image {
    use async_trait::async_trait;
    use layer1_public::rest::{AgentLifecycleImageReference, AgentLifecycleProvisioningError};

    #[async_trait]
    pub(crate) trait ImageResolver: Send + Sync {
        fn retirement_enabled(&self) -> bool {
            false
        }

        async fn resolve(
            &self,
            delegated_credential: Option<&str>,
            image: &AgentLifecycleImageReference,
        ) -> Result<String, AgentLifecycleProvisioningError>;

        async fn resolve_retained(
            &self,
            delegated_credential: Option<&str>,
            image: &AgentLifecycleImageReference,
            _pinned_reference: &str,
        ) -> Result<String, AgentLifecycleProvisioningError> {
            self.resolve(delegated_credential, image).await
        }
    }

    /// Refuse new custom image selections while preserving persisted runtime pins.
    pub(crate) struct RetiredImageResolver;

    #[async_trait]
    impl ImageResolver for RetiredImageResolver {
        fn retirement_enabled(&self) -> bool {
            true
        }

        async fn resolve(
            &self,
            _delegated_credential: Option<&str>,
            _image: &AgentLifecycleImageReference,
        ) -> Result<String, AgentLifecycleProvisioningError> {
            Err(AgentLifecycleProvisioningError::ImageSelectionUnsupported)
        }
    }

    pub(crate) use cma_sandbox_ops::lifecycle_image::valid_immutable_image;
}
mod repository_preflight;
pub(crate) mod runtime_canary;
#[path = "agent_lifecycle_policy_port.rs"]
mod task_policy;
pub(crate) use image::{valid_immutable_image, ImageResolver, RetiredImageResolver};
pub(crate) mod validation {
    use crate::store::LifecycleBehavior;
    use cma_sandbox_ops::lifecycle_creation_refusal_rules::{
        lifecycle_creation_refusal, LifecycleAdmissionFailure, LifecycleCreationRefusal,
    };
    use cma_sandbox_ops::lifecycle_profile_defaults_rules::{
        lifecycle_profile_model, lifecycle_profile_modes, LifecycleProfileModeError,
    };
    use cma_sandbox_ops::lifecycle_repository_location_rules::{
        lifecycle_repository_location, LifecycleRepository, LifecycleRepositoryLocation,
    };
    use cma_sandbox_ops::lifecycle_repository_source_rules::{
        lifecycle_checkout_ref, lifecycle_repository_source, RepositorySource,
    };
    use cma_sandbox_ops::lifecycle_request_identity_rules::{
        lifecycle_connection_request_id, lifecycle_image_request_id, lifecycle_skill_roster, LifecycleSkillRequest,
    };
    use cma_sandbox_ops::lifecycle_request_text_rules::{lifecycle_request_message, lifecycle_request_name};
    use cma_sandbox_ops::lifecycle_service_selection_rules::{
        lifecycle_services, LifecycleServiceError,
    };
    use cma_sandbox_ops::lifecycle_setup;
    use cma_sandbox_ops::lifecycle_setup_rules::{
        admitted_first_message_purpose, MessagePurpose, SetupBehavior,
    };
    use cma_sandbox_ops::lifecycle_validation_rules::{
        lifecycle_context, lifecycle_initial_title, lifecycle_retained_context,
        lifecycle_service_limit, ContextDecision,
        LifecycleTitleMode,
    };
    use layer1_public::rest::{
        AgentLifecycleCreateRequest, AgentLifecyclePermissions, AgentLifecycleProfile,
        AgentLifecycleProvisioningError,
    };
    use layer2_core::profiles::{
        AgentProfileContent, SkillRef, SkillSource, WorkspaceLocation,
    };
    use layer2_core::sandbox::{
        AgentServiceError, FirstMessagePurpose, SandboxServiceError, WorkspaceServiceError,
    };
    use url::Url;

    // formal: blocked — Keep the Layer 1 repository's original JSON encoding for the setup builder.
    fn repository_json(request: &AgentLifecycleCreateRequest) -> Option<String> {
        // JSON quotation keeps user-supplied URL/ref data distinct from instructions.
        request
            .repository
            .as_ref()
            .map(|repository| serde_json::to_string(repository).expect("repository is serializable"))
    }

    // formal: core — Supply the Layer 1 fields to the Ops setup builder.
    pub(super) fn setup_message(request: &AgentLifecycleCreateRequest) -> String {
        lifecycle_setup::setup_message_for(
            false,
            request.machine_included,
            repository_json(request).as_deref(),
        )
    }

    // formal: core — Supply the Layer 1 machine flag for the public repository builder.
    pub(super) fn public_repository_setup_message(request: &AgentLifecycleCreateRequest) -> String {
        lifecycle_setup::setup_message_for(true, request.machine_included, None)
    }

    // formal: blocked — Project each original Store behavior to the matching Ops tag. | CMA LifecycleBehavior | cma_sandbox_ops::lifecycle_setup::admitted::admitted_first_message | lifecycle_setup::admitted_setup_preserves_source_bytes_and_lazy_fallback
    fn setup_behavior(behavior: LifecycleBehavior) -> SetupBehavior {
        match behavior {
            LifecycleBehavior::Legacy => SetupBehavior::Legacy,
            LifecycleBehavior::PromptRepository => SetupBehavior::PromptRepository,
            LifecycleBehavior::ManagedRepository => SetupBehavior::ManagedRepository,
            LifecycleBehavior::RepositoryChoice => SetupBehavior::RepositoryChoice,
            LifecycleBehavior::PublicRepository => SetupBehavior::PublicRepository,
        }
    }

    #[cfg(test)]
    pub(super) fn first_message(request: &AgentLifecycleCreateRequest) -> String {
        lifecycle_setup::first_message(repository_json(request).as_deref())
    }

    // formal: blocked — Borrow the exact stored behavior and optional messages and supply the lazy Layer 1 repository codec for the Ops source rule.
    pub(super) fn admitted_first_message(input: &crate::store::LifecycleInput) -> Option<String> {
        lifecycle_setup::admitted::admitted_first_message(
            input.request.initial_message.as_deref(),
            input.setup_message.as_deref(),
            setup_behavior(input.behavior),
            || repository_json(&input.request),
        )
    }

    // formal: core — Convert the purpose selected by Ops to the original Sandbox record tag.
    pub(super) fn first_message_purpose(request: &AgentLifecycleCreateRequest) -> FirstMessagePurpose {
        match admitted_first_message_purpose(request.initial_message.as_deref()) {
            MessagePurpose::Task => FirstMessagePurpose::Task,
            MessagePurpose::Setup => FirstMessagePurpose::Setup,
        }
    }

    // formal: core — Map each Layer 1 title tag and keep the title selected by Ops. | cma_sandbox_ops::lifecycle_validation_rules::lifecycle_initial_title
    pub(super) fn initial_title(request: &AgentLifecycleCreateRequest) -> Option<String> {
        use layer1_public::rest::AgentLifecycleTitleMode;

        let mode = request.title_mode.as_ref().map(|mode| match mode {
            AgentLifecycleTitleMode::Automatic => LifecycleTitleMode::Automatic,
            AgentLifecycleTitleMode::Named => LifecycleTitleMode::Named,
        });
        lifecycle_initial_title(mode, &request.name).map(str::to_owned)
    }

    // formal: blocked — Parse the original URL and return the first validation refusal. | URL parsing and the Layer 1 template | cma_sandbox_ops::lifecycle_repository_source_rules::lifecycle_repository_source | agent_lifecycle::validation::request_tests::request_refuses_in_the_existing_order
    pub(super) fn validate_request(
        request: &AgentLifecycleCreateRequest,
    ) -> Result<(), AgentLifecycleProvisioningError> {
        request.validate_template()?;
        if !lifecycle_request_name(&request.name) {
            return Err(AgentLifecycleProvisioningError::Invalid(
                "name must contain 1-80 non-control bytes".into(),
            ));
        }
        if !lifecycle_request_message(
            request.initial_message.as_deref(),
            layer2_core::sandbox::MAX_FIRST_MESSAGE_BYTES,
        ) {
            return Err(AgentLifecycleProvisioningError::Invalid(
                "initial_message must contain non-whitespace text and at most 262144 UTF-8 bytes"
                    .into(),
            ));
        }
        match lifecycle_context(
            request.initial_message.is_some(),
            request.repository.is_some(),
            request.sandbox_id.is_some(),
            request.workspace_id.is_some(),
        ) {
            ContextDecision::RepositoryNeedsNew => return Err(AgentLifecycleProvisioningError::Invalid(
                "repository tasks require a new Sandbox; existing Workspace and Sandbox context cannot be replaced".into(),
            )),
            ContextDecision::ChooseOne => return Err(AgentLifecycleProvisioningError::Invalid(
                "choose either sandbox_id or workspace_id".into(),
            )),
            ContextDecision::Allowed => (),
        }
        if !lifecycle_retained_context(
            request.workspace_id.as_ref().map(|id| id.as_bytes()),
            request.sandbox_id.as_ref().map(|id| id.as_bytes()),
            request.image.is_some(),
        ) {
            return Err(AgentLifecycleProvisioningError::Invalid(
                "an existing Sandbox or Workspace requires a valid id and inherits its runtime image".into(),
            ));
        }
        if !lifecycle_image_request_id(request.image.as_ref().map(|image| image.id.as_str())) {
            return Err(AgentLifecycleProvisioningError::Invalid("image id is invalid".into()));
        }
        if let Some(repository) = &request.repository {
            if !lifecycle_connection_request_id(repository.connection_id.as_deref().map(str::as_bytes))
            {
                return Err(AgentLifecycleProvisioningError::Invalid(
                    "GitHub connection id is invalid".into(),
                ));
            }
            let parsed = Url::parse(&repository.url).map_err(|_| {
                AgentLifecycleProvisioningError::Invalid("repository URL is invalid".into())
            })?;
            let segments: Vec<_> = parsed.path().trim_matches('/').split('/').collect();
            let task = request.initial_message.is_some();
            if !lifecycle_repository_source(
                RepositorySource {
                    scheme: parsed.scheme(),
                    host: parsed.host_str(),
                    username: parsed.username(),
                    password: parsed.password().is_some(),
                    port: parsed.port().is_some(),
                    query: parsed.query().is_some(),
                    fragment: parsed.fragment().is_some(),
                    segments: &segments,
                },
                task,
            ) {
                return Err(AgentLifecycleProvisioningError::Invalid(
                    "repository must be an HTTPS GitHub URL".into(),
                ));
            }
            if repository.reference.as_deref().is_some_and(|reference| {
                !lifecycle_checkout_ref(reference, task)
            }) {
                return Err(AgentLifecycleProvisioningError::Invalid(
                    "repository ref is invalid".into(),
                ));
            }
        }
        Ok(())
    }

    pub(super) fn agent_content(
        profile: &AgentLifecycleProfile,
    ) -> Result<AgentProfileContent, AgentLifecycleProvisioningError> {
        agent_content_for(profile, LifecycleBehavior::PromptRepository)
    }

    // formal: blocked — Build the original profile from the proved modes, ID roster and model. | Layer 1 DTO and Domain profile validator | cma_sandbox_ops::lifecycle_request_identity_rules::lifecycle_skill_roster | lifecycle_validation::skill_roster_keeps_the_original_versions_and_checks_later_entries
    pub(crate) fn agent_content_for(
        profile: &AgentLifecycleProfile,
        behavior: LifecycleBehavior,
    ) -> Result<AgentProfileContent, AgentLifecycleProvisioningError> {
        let behavior = setup_behavior(behavior);
        let (thinking_effort, permission_level) = lifecycle_profile_modes(
            behavior,
            profile.reasoning_effort.as_deref(),
            profile.permission_mode.as_deref(),
        )
        .map_err(|error| match error {
            LifecycleProfileModeError::Reasoning(other) => AgentLifecycleProvisioningError::Invalid(
                format!("unsupported reasoning_effort {other}"),
            ),
            LifecycleProfileModeError::Permission(other) => AgentLifecycleProvisioningError::Invalid(
                format!("unsupported permission_mode {other}"),
            ),
        })?;
        let skills: Vec<_> = profile.skills.iter().map(|skill| LifecycleSkillRequest {
            id: &skill.id,
            version: skill.version.as_deref(),
        }).collect();
        let skills = lifecycle_skill_roster(&skills).ok_or_else(|| {
            AgentLifecycleProvisioningError::Invalid("skill id is invalid".into())
        })?;
        let skills = skills.iter().map(|skill| SkillRef {
            source: SkillSource::Ornn,
            id: layer2_core::SkillId::new(skill.id),
            version: skill.version.map(str::to_owned),
        }).collect();
        let value = AgentProfileContent {
            isolated_agent: false,
            model: lifecycle_profile_model(behavior, profile.model.as_deref()).map(str::to_owned),
            thinking_effort,
            permission_level,
            skills,
            system_prompt: profile.system_prompt.clone().unwrap_or_default(),
        };
        value
            .validate()
            .map_err(|error| AgentLifecycleProvisioningError::Invalid(error.to_string()))?;
        Ok(value)
    }

    pub(super) fn services(
        permissions: &AgentLifecyclePermissions,
    ) -> Result<Vec<layer2_core::ServiceId>, AgentLifecycleProvisioningError> {
        services_for(permissions, LifecycleBehavior::PromptRepository)
    }

    // formal: core — Return the proved service roster through the original identifier and API wrappers. | cma_sandbox_ops::lifecycle_service_selection_rules::lifecycle_services
    pub(super) fn services_for(
        permissions: &AgentLifecyclePermissions,
        behavior: LifecycleBehavior,
    ) -> Result<Vec<layer2_core::ServiceId>, AgentLifecycleProvisioningError> {
        if !lifecycle_service_limit(permissions.services.len()) {
            return Err(AgentLifecycleProvisioningError::Invalid(
                "at most 64 services may be selected".into(),
            ));
        }
        let requested: Vec<&str> = permissions.services.iter().map(String::as_str).collect();
        let services = lifecycle_services(
            setup_behavior(behavior),
            crate::config::REQUIRED_BASELINE_SERVICES,
            &requested,
        )
        .map_err(|error| {
            let detail = match error {
                LifecycleServiceError::Limit => "at most 64 services may be selected",
                LifecycleServiceError::Invalid => "service id is invalid",
            };
            AgentLifecycleProvisioningError::Invalid(detail.into())
        })?;
        Ok(services.into_iter().map(layer2_core::ServiceId::new).collect())
    }

    // formal: blocked — Bind the proved location to the original Workspace record, retaining the provider's archive URL validation. | layer3_adapter::public_repository_archive_url | cma_sandbox_ops::lifecycle_repository_location_rules::lifecycle_repository_location | lifecycle_validation::repository_location_keeps_the_original_source_and_identity
    pub(super) fn repository_location(
        request: &AgentLifecycleCreateRequest,
        behavior: LifecycleBehavior,
        operation_id: &str,
    ) -> Result<WorkspaceLocation, AgentLifecycleProvisioningError> {
        let repository = request
            .repository
            .as_ref()
            .map(|repository| LifecycleRepository {
                url: repository.url.as_str(),
                reference: repository.reference.as_deref(),
                connection: repository.connection_id.as_deref(),
                operation_present: repository.operation.is_some(),
            });
        let location = lifecycle_repository_location(
            setup_behavior(behavior),
            repository,
            request.initial_message.is_some(),
            operation_id,
        );
        match location {
            LifecycleRepositoryLocation::Unavailable => {
                Err(AgentLifecycleProvisioningError::Unavailable)
            }
            LifecycleRepositoryLocation::PublicSnapshot {
                url,
                commit,
                operation_id,
            } => {
                layer3_adapter::public_repository_archive_url(url, commit)
                    .ok_or(AgentLifecycleProvisioningError::Unavailable)?;
                Ok(WorkspaceLocation::PublicRepositorySnapshot {
                    url: url.into(),
                    commit: commit.into(),
                    operation_id: operation_id.into(),
                })
            }
            LifecycleRepositoryLocation::ConnectedSnapshot {
                url,
                reference,
                connection,
            } => Ok(WorkspaceLocation::RepositorySnapshot {
                url: url.into(),
                reference: reference.map(str::to_owned),
                connection_id: connection.map(str::to_owned),
            }),
            LifecycleRepositoryLocation::LegacyRepository { url, reference } => {
                Ok(WorkspaceLocation::GitRepository {
                    url: url.into(),
                    reference: reference.map(str::to_owned),
                })
            }
            LifecycleRepositoryLocation::Directory(name) => {
                Ok(WorkspaceLocation::Directory { name: name.into() })
            }
        }
    }

    // formal: blocked — Project the actual Sandbox error tag and preserve its original public detail. | Layer 2 errors and Display | cma_sandbox_ops::lifecycle_resource_refusal_rules::lifecycle_sandbox_refusal | lifecycle_validation::resource_refusals_preserve_quota_and_exact_public_families
    pub(super) fn sandbox_error(error: SandboxServiceError) -> AgentLifecycleProvisioningError {
        use cma_sandbox_ops::lifecycle_resource_refusal_rules::{lifecycle_sandbox_refusal, LifecycleSandboxFailure};
        let failure = match error {
            SandboxServiceError::Forbidden => LifecycleSandboxFailure::Forbidden,
            SandboxServiceError::SandboxLimitReached { limit, live, usage } => LifecycleSandboxFailure::SandboxLimitReached { limit, live, usage },
            original @ SandboxServiceError::NameConflict => LifecycleSandboxFailure::NameConflict(original),
            original @ SandboxServiceError::SandboxOriginConflict => LifecycleSandboxFailure::SandboxOriginConflict(original),
            original @ SandboxServiceError::NotFound => LifecycleSandboxFailure::NotFound(original),
            original @ SandboxServiceError::ProfileNotFound => LifecycleSandboxFailure::ProfileNotFound(original),
            original @ SandboxServiceError::InvalidName => LifecycleSandboxFailure::InvalidName(original),
            original @ SandboxServiceError::InvalidOrigin => LifecycleSandboxFailure::InvalidOrigin(original),
            original @ SandboxServiceError::TrustConfirmationRequired { .. } => LifecycleSandboxFailure::TrustConfirmationRequired(original),
            original @ SandboxServiceError::InvalidServiceAccess => LifecycleSandboxFailure::InvalidServiceAccess(original),
            SandboxServiceError::AccountDeletionInProgress => LifecycleSandboxFailure::AccountDeletionInProgress,
            SandboxServiceError::CredentialSetupRequired => LifecycleSandboxFailure::CredentialSetupRequired,
            SandboxServiceError::ConnectionsRequired { .. } => LifecycleSandboxFailure::ConnectionsRequired,
            SandboxServiceError::AlwaysOnApprovalRequired => LifecycleSandboxFailure::AlwaysOnApprovalRequired,
            SandboxServiceError::GlobalCapacityReached => LifecycleSandboxFailure::GlobalCapacityReached,
            SandboxServiceError::Budget(_) => LifecycleSandboxFailure::Budget,
            SandboxServiceError::AdmissionPaused => LifecycleSandboxFailure::AdmissionPaused,
            SandboxServiceError::InvalidState => LifecycleSandboxFailure::InvalidState,
            SandboxServiceError::RetirementCleanupInProgress => LifecycleSandboxFailure::RetirementCleanupInProgress,
            SandboxServiceError::ServiceAccessRequiresPause => LifecycleSandboxFailure::ServiceAccessRequiresPause,
            SandboxServiceError::Corrupt(_) => LifecycleSandboxFailure::Corrupt,
            SandboxServiceError::Unavailable(_) => LifecycleSandboxFailure::Unavailable,
        };
        use cma_sandbox_ops::lifecycle_resource_refusal_rules::LifecycleSandboxRefusal;
        match lifecycle_sandbox_refusal(failure) {
            LifecycleSandboxRefusal::Resource(refusal) => resource_refusal(refusal),
            LifecycleSandboxRefusal::Limit { limit, live, usage } =>
                AgentLifecycleProvisioningError::SandboxLimitReached { limit, live, quota_usage: Some(usage) },
        }
    }

    // formal: blocked — Project the actual Workspace error tag and preserve its original public detail. | Layer 2 errors and Display | cma_sandbox_ops::lifecycle_resource_refusal_rules::lifecycle_workspace_refusal | lifecycle_validation::resource_refusals_preserve_quota_and_exact_public_families
    pub(super) fn workspace_error(error: WorkspaceServiceError) -> AgentLifecycleProvisioningError {
        use cma_sandbox_ops::lifecycle_resource_refusal_rules::{lifecycle_workspace_refusal, LifecycleWorkspaceFailure};
        let failure = match error {
            WorkspaceServiceError::Forbidden => LifecycleWorkspaceFailure::Forbidden,
            WorkspaceServiceError::NotFound => LifecycleWorkspaceFailure::NotFound,
            original @ WorkspaceServiceError::SandboxNotReady => LifecycleWorkspaceFailure::SandboxNotReady(original),
            original @ WorkspaceServiceError::NameConflict => LifecycleWorkspaceFailure::NameConflict(original),
            original @ WorkspaceServiceError::LimitReached { .. } => LifecycleWorkspaceFailure::LimitReached(original),
            original @ WorkspaceServiceError::OriginConflict => LifecycleWorkspaceFailure::OriginConflict(original),
            original @ WorkspaceServiceError::ProfileNotFound => LifecycleWorkspaceFailure::ProfileNotFound(original),
            original @ WorkspaceServiceError::InvalidProfile(_) => LifecycleWorkspaceFailure::InvalidProfile(original),
            original @ WorkspaceServiceError::InvalidOrigin => LifecycleWorkspaceFailure::InvalidOrigin(original),
            WorkspaceServiceError::Connection(_) => LifecycleWorkspaceFailure::Connection,
            WorkspaceServiceError::RemovalSandboxPaused => LifecycleWorkspaceFailure::RemovalSandboxPaused,
            WorkspaceServiceError::HasLiveAgents => LifecycleWorkspaceFailure::HasLiveAgents,
            WorkspaceServiceError::TrustConfirmationRequired { .. } => LifecycleWorkspaceFailure::TrustConfirmationRequired,
            WorkspaceServiceError::RecoveryConflict => LifecycleWorkspaceFailure::RecoveryConflict,
            WorkspaceServiceError::Budget(_) => LifecycleWorkspaceFailure::Budget,
            WorkspaceServiceError::AdmissionPaused => LifecycleWorkspaceFailure::AdmissionPaused,
            WorkspaceServiceError::Corrupt(_) => LifecycleWorkspaceFailure::Corrupt,
            WorkspaceServiceError::Unavailable(_) => LifecycleWorkspaceFailure::Unavailable,
        };
        resource_refusal(lifecycle_workspace_refusal(failure))
    }

    // formal: blocked — Project the Domain prerequisite and serialize the selected services at the original request target. | Layer 1 JSON target and Sandbox Domain error | cma_sandbox_ops::lifecycle_connection_refusal_rules::lifecycle_connection_refusal | agent_lifecycle::validation::request_tests::connection_refusal_uses_the_original_target_and_each_service
    pub(super) fn connection_error(
        error: layer2_core::sandbox::SandboxCredentialPrerequisiteError,
        target: serde_json::Value,
    ) -> AgentLifecycleProvisioningError {
        use cma_sandbox_ops::lifecycle_connection_refusal_rules::{
            lifecycle_connection_refusal, LifecycleConnectionFailure, LifecycleConnectionRefusal,
        };
        use layer2_core::sandbox::SandboxCredentialPrerequisiteError;
        let failure = match error {
            SandboxCredentialPrerequisiteError::ConnectionsRequired { services } =>
                LifecycleConnectionFailure::ConnectionsRequired(services),
            SandboxCredentialPrerequisiteError::SetupRequired =>
                LifecycleConnectionFailure::SetupRequired,
            SandboxCredentialPrerequisiteError::Unavailable(detail) =>
                LifecycleConnectionFailure::Unavailable(detail),
        };
        match lifecycle_connection_refusal(failure) {
            LifecycleConnectionRefusal::Services(services) =>
                AgentLifecycleProvisioningError::ConnectionRequired {
                    services: services.into_iter().map(|service| service.to_string()).collect(),
                    connection_target: target,
                },
            LifecycleConnectionRefusal::Setup(service) =>
                AgentLifecycleProvisioningError::ConnectionRequired {
                    services: vec![service.into()],
                    connection_target: target,
                },
            LifecycleConnectionRefusal::Unavailable => AgentLifecycleProvisioningError::Unavailable,
        }
    }

    // formal: blocked — Project the actual Agent error tag and preserve its original public detail. | Layer 2 errors and Display | cma_sandbox_ops::lifecycle_resource_refusal_rules::lifecycle_agent_refusal | lifecycle_validation::resource_refusals_preserve_quota_and_exact_public_families
    pub(super) fn agent_error(error: AgentServiceError) -> AgentLifecycleProvisioningError {
        use cma_sandbox_ops::lifecycle_resource_refusal_rules::{lifecycle_agent_refusal, LifecycleAgentFailure};
        let failure = match error {
            AgentServiceError::Forbidden => LifecycleAgentFailure::Forbidden,
            AgentServiceError::InvalidRequest(detail) => LifecycleAgentFailure::InvalidRequest(detail),
            original @ AgentServiceError::CreationConflict => LifecycleAgentFailure::CreationConflict(original),
            original @ AgentServiceError::StatusConflict { .. } => LifecycleAgentFailure::StatusConflict(original),
            original @ AgentServiceError::WorkConflict { .. } => LifecycleAgentFailure::WorkConflict(original),
            original @ AgentServiceError::StopReasonConflict => LifecycleAgentFailure::StopReasonConflict(original),
            original @ AgentServiceError::ControlConflict => LifecycleAgentFailure::ControlConflict(original),
            AgentServiceError::Connection(_) => LifecycleAgentFailure::Connection,
            AgentServiceError::ProfileNotFound => LifecycleAgentFailure::ProfileNotFound,
            AgentServiceError::WorkspaceNotFound => LifecycleAgentFailure::WorkspaceNotFound,
            AgentServiceError::NotFound => LifecycleAgentFailure::NotFound,
            AgentServiceError::WorkspaceNotReady => LifecycleAgentFailure::WorkspaceNotReady,
            AgentServiceError::SandboxNotReady => LifecycleAgentFailure::SandboxNotReady,
            AgentServiceError::CapabilityUnsupported { .. } => LifecycleAgentFailure::CapabilityUnsupported,
            AgentServiceError::RestartRuntimeUnsupported => LifecycleAgentFailure::RestartRuntimeUnsupported,
            AgentServiceError::RestartTurnUnsettled => LifecycleAgentFailure::RestartTurnUnsettled,
            AgentServiceError::LimitReached { .. } => LifecycleAgentFailure::LimitReached,
            AgentServiceError::WorktreeRecoveryConflict => LifecycleAgentFailure::WorktreeRecoveryConflict,
            AgentServiceError::LogCapacityExceeded => LifecycleAgentFailure::LogCapacityExceeded,
            AgentServiceError::Budget(_) => LifecycleAgentFailure::Budget,
            AgentServiceError::AdmissionPaused => LifecycleAgentFailure::AdmissionPaused,
            AgentServiceError::ModelFundingUnsupported => LifecycleAgentFailure::ModelFundingUnsupported,
            AgentServiceError::Corrupt(_) => LifecycleAgentFailure::Corrupt,
            AgentServiceError::Unavailable(_) => LifecycleAgentFailure::Unavailable,
        };
        resource_refusal(lifecycle_agent_refusal(failure))
    }

    // formal: no decision — Render each selected response and retain its original public payload.
    fn resource_refusal(
        refusal: cma_sandbox_ops::lifecycle_resource_refusal_rules::LifecycleResourceRefusal<impl std::fmt::Display>,
    ) -> AgentLifecycleProvisioningError {
        use cma_sandbox_ops::lifecycle_resource_refusal_rules::LifecycleResourceRefusal;
        match refusal {
            LifecycleResourceRefusal::Forbidden => AgentLifecycleProvisioningError::Forbidden,
            LifecycleResourceRefusal::Conflict(error) => AgentLifecycleProvisioningError::Conflict(error.to_string()),
            LifecycleResourceRefusal::Invalid(error) => AgentLifecycleProvisioningError::Invalid(error.to_string()),
            LifecycleResourceRefusal::InvalidDetail(detail) => AgentLifecycleProvisioningError::Invalid(detail),
            LifecycleResourceRefusal::Unavailable => AgentLifecycleProvisioningError::Unavailable,
        }
    }

    // formal: core — Project the original CMA tag or Store error and render the proved refusal. | cma_sandbox_ops::lifecycle_creation_refusal_rules::lifecycle_creation_refusal
    pub(super) fn creation_error(
        error: crate::store::LifecycleCreateError,
    ) -> AgentLifecycleProvisioningError {
        use crate::store::LifecycleCreateError;
        let failure = match &error {
            LifecycleCreateError::AdmissionPaused => LifecycleAdmissionFailure::AdmissionPaused,
            LifecycleCreateError::HomeCapacity => LifecycleAdmissionFailure::HomeCapacity,
            LifecycleCreateError::StaleReleasedRuntime => LifecycleAdmissionFailure::StaleReleasedRuntime,
            LifecycleCreateError::Store(error) => LifecycleAdmissionFailure::Store(error),
        };
        creation_refusal(lifecycle_creation_refusal(failure))
    }

    // formal: core — Apply the same lifecycle refusal to a standalone Store error. | cma_sandbox_ops::lifecycle_creation_refusal_rules::lifecycle_creation_refusal
    pub(super) fn operation_error(error: layer2_core::StoreError) -> AgentLifecycleProvisioningError {
        creation_refusal(lifecycle_creation_refusal(LifecycleAdmissionFailure::Store(&error)))
    }

    // formal: no decision — Render each proved lifecycle refusal as its original public response.
    fn creation_refusal(refusal: LifecycleCreationRefusal) -> AgentLifecycleProvisioningError {
        match refusal {
            LifecycleCreationRefusal::AdmissionPaused => AgentLifecycleProvisioningError::AdmissionPaused,
            LifecycleCreationRefusal::HomeCapacity => AgentLifecycleProvisioningError::HomeCapacity,
            LifecycleCreationRefusal::Conflict(detail) => AgentLifecycleProvisioningError::Conflict(detail.into()),
            LifecycleCreationRefusal::Unavailable => AgentLifecycleProvisioningError::Unavailable,
        }
    }

    // formal: blocked — Project the exact profile error before rendering the original detail. | Layer 2 profile errors and Display | cma_sandbox_ops::lifecycle_profile_refusal_rules::lifecycle_profile_refusal | lifecycle_validation::profile_refusal_keeps_only_the_existing_details
    pub(super) fn profile_error(
        error: layer2_core::profiles::ProfileCreationError,
    ) -> AgentLifecycleProvisioningError {
        use cma_sandbox_ops::lifecycle_profile_refusal_rules::{
            lifecycle_profile_refusal, LifecycleProfileFailure, LifecycleProfileRefusal,
            LifecycleProfileStoreFailure,
        };
        use layer2_core::profiles::{store::ProfileStoreError, ProfileCreationError};
        let failure = match &error {
            ProfileCreationError::Forbidden => LifecycleProfileFailure::Forbidden,
            ProfileCreationError::Conflict => LifecycleProfileFailure::Conflict(&error),
            ProfileCreationError::Invalid(_) => LifecycleProfileFailure::Invalid(&error),
            ProfileCreationError::Store(store) => {
                let kind = match store {
                    ProfileStoreError::NotFound => LifecycleProfileStoreFailure::NotFound,
                    ProfileStoreError::Duplicate => LifecycleProfileStoreFailure::Duplicate,
                    ProfileStoreError::Conflict => LifecycleProfileStoreFailure::Conflict,
                    ProfileStoreError::ReferenceUnavailable => LifecycleProfileStoreFailure::ReferenceUnavailable,
                    ProfileStoreError::Protected => LifecycleProfileStoreFailure::Protected,
                    ProfileStoreError::Unavailable(_) => LifecycleProfileStoreFailure::Unavailable,
                    ProfileStoreError::Corrupt(_) => LifecycleProfileStoreFailure::Corrupt,
                    ProfileStoreError::Validation(_) => LifecycleProfileStoreFailure::Validation,
                };
                LifecycleProfileFailure::Store(kind, &error)
            }
        };
        match lifecycle_profile_refusal(failure) {
            LifecycleProfileRefusal::Forbidden => AgentLifecycleProvisioningError::Forbidden,
            LifecycleProfileRefusal::Conflict(error) => AgentLifecycleProvisioningError::Conflict(error.to_string()),
            LifecycleProfileRefusal::Invalid(error) => AgentLifecycleProvisioningError::Invalid(error.to_string()),
            LifecycleProfileRefusal::Unavailable => AgentLifecycleProvisioningError::Unavailable,
        }
    }

    #[cfg(test)]
    mod request_tests;
}
use validation::{
    agent_content, agent_error, repository_location, sandbox_error, services, validate_request,
    workspace_error,
};

pub(crate) use profiles::canary_sandbox_content;
#[cfg(test)]
pub(crate) use profiles::prepared_default_agent_profile;
pub(crate) use profiles::prepared_default_agent_profile_for;

pub(crate) struct InlineAgentLifecycle {
    sandbox: Arc<SandboxService>,
    workspaces: Arc<WorkspaceService>,
    agents: Arc<AgentService>,
    agent_records: Arc<dyn layer2_core::sandbox::store::AgentStore>,
    agent_page_origin: layer1_public::agent_page::AgentPageOrigin,
    profiles: Arc<PrivateProfileCreationService>,
    image_resolver: Arc<dyn ImageResolver>,
    bounds: ProfileCapacityBounds,
    capacity: layer3_adapter::SandboxCapacity,
    machine_sandbox_image: Option<String>,
    /// When set, the machine image is this source's release at admission.
    released: OnceLock<Arc<dyn layer3_adapter::ReleasedRuntimeSource>>,
    operations: Arc<MongoAgentLifecycleStore>,
    native_prepared: Option<Arc<crate::store::MongoSandboxStore>>,
    desktop: Option<Arc<layer2_core::sandbox::desktop_creation::DesktopCreationService>>,
    self_ref: OnceLock<Weak<Self>>,
    task_experience: OnceLock<Arc<layer2_core::sandbox::task_experience::TaskExperiencePolicy>>,
    session_guidance: OnceLock<&'static str>,
    failure_metadata_enabled: OnceLock<bool>,
    repository_preflight: OnceLock<Arc<dyn repository_preflight::RepositoryReadiness>>,
    managed_repository_preflight: OnceLock<bool>,
    managed_repository_broker: OnceLock<Arc<crate::trigger::CmaServiceConnectionBroker>>,
    managed_repository_runtime_images: OnceLock<(String, Vec<String>)>,
    public_repository_images: OnceLock<std::collections::BTreeSet<String>>,
    public_repository_writer: OnceLock<bool>,
    #[cfg(test)]
    public_repository_probe: OnceLock<Arc<dyn repository_preflight::PublicRepositoryReadiness>>,
    worker_slots: Arc<tokio::sync::Semaphore>,
    creation_wake: Arc<tokio::sync::Notify>,
    takeover_wake: Arc<tokio::sync::Notify>,
    custody: OnceLock<custody::LifecycleRouting>,
    tasks: LifecycleDrain,
    #[cfg(test)]
    fixture_worker_finished: tokio::sync::Notify,
}

impl LifecycleInput {
    pub(crate) fn captured_limits(&self) -> layer2_core::sandbox::SandboxLimits {
        // Capacity was introduced with expandable inline Sandboxes. Historical
        // admissions must recreate their original immutable one-slot profile.
        let maximum = if self.capacity.is_some() { 16 } else { 1 };
        layer2_core::sandbox::SandboxLimits {
            max_workspaces: maximum,
            max_agents_per_workspace: maximum,
        }
    }

    pub(crate) fn captured_capacity(
        &self,
        bounds: layer2_core::profiles::ProfileCapacityBounds,
    ) -> layer3_adapter::SandboxCapacity {
        self.capacity.unwrap_or(layer3_adapter::SandboxCapacity {
            cpu_millis: bounds.min_cpu_millis,
            memory_mib: bounds.min_memory_mib,
        })
    }
}

struct ProvisionInput {
    creation_fence: Option<layer2_core::sandbox::store::CreationFence>,
    behavior: LifecycleBehavior,
    first_message: Option<String>,
    request: AgentLifecycleCreateRequest,
    runtime_image: Option<String>,
    capacity: layer3_adapter::SandboxCapacity,
    limits: layer2_core::sandbox::SandboxLimits,
    sandbox_availability: layer2_core::profiles::SandboxProfileAvailability,
    key: String,
    lease: LifecycleLease,
    existing_sandbox_id: Option<String>,
    existing_agent_id: Option<String>,
    actor: Option<layer2_core::resource_access::ResourceActor>,
    canary_profiles: Option<crate::store::CanaryProfiles>,
    repository_access_pin: Option<crate::store::RepositoryAccessPin>,
}

// formal: blocked — Forward the original recorded Agent and parents to the Ops validator before projecting its public error. | Public API error conversion | recorded_lifecycle_agent | lifecycle_bootstrap::bootstrap_parent_routes
fn validate_recorded_agent(
    agent: &Agent,
    sandbox_id: &SandboxId,
    workspace_id: &WorkspaceId,
    operation_id: &str,
) -> Result<(), AgentLifecycleProvisioningError> {
    bootstrap_ops::validate_recorded_agent(agent, sandbox_id, workspace_id, operation_id)
        .map_err(bootstrap_error)
}

// formal: no decision — Translate each original Ops error variant through the corresponding public API constructor.
fn bootstrap_error(error: bootstrap_ops::BootstrapError) -> AgentLifecycleProvisioningError {
    match error {
        bootstrap_ops::BootstrapError::Sandbox(error) => sandbox_error(error),
        bootstrap_ops::BootstrapError::Workspace(error) => workspace_error(error),
        bootstrap_ops::BootstrapError::Conflict(detail) => {
            AgentLifecycleProvisioningError::Conflict(detail)
        }
        bootstrap_ops::BootstrapError::Unavailable => AgentLifecycleProvisioningError::Unavailable,
    }
}

impl InlineAgentLifecycle {
    // formal: blocked — Forward the original caller and bootstrap target to the Ops reservation before projecting its public error. | Sandbox and Workspace services | reserve_bootstrap_workspace | lifecycle_bootstrap::bootstrap_parent_routes
    async fn reserve_bootstrap_workspace(
        &self,
        caller: &Caller,
        sandbox_id: &SandboxId,
        sandbox_profile: &SandboxProfileRef,
        workspace_profile: &WorkspaceProfileRef,
        operation_id: &str,
        lifecycle_token: Option<&str>,
    ) -> Result<WorkspaceId, AgentLifecycleProvisioningError> {
        bootstrap_ops::reserve_bootstrap_workspace(
            &self.sandbox,
            &self.workspaces,
            caller,
            bootstrap_ops::BootstrapTarget {
                sandbox_id,
                sandbox_profile,
                workspace_profile,
                operation_id,
                lifecycle_token,
            },
        )
        .await
        .map_err(bootstrap_error)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        sandbox: Arc<SandboxService>,
        workspaces: Arc<WorkspaceService>,
        agents: Arc<AgentService>,
        agent_records: Arc<dyn layer2_core::sandbox::store::AgentStore>,
        agent_page_origin: layer1_public::agent_page::AgentPageOrigin,
        profile_store: Arc<dyn BotProfileStore>,
        image_resolver: Arc<dyn ImageResolver>,
        bounds: ProfileCapacityBounds,
        capacity: layer3_adapter::SandboxCapacity,
        machine_sandbox_image: Option<String>,
        scanner: Arc<dyn layer2_core::profiles::PublicValueScanner>,
        operations: Arc<MongoAgentLifecycleStore>,
        native_prepared: Option<Arc<crate::store::MongoSandboxStore>>,
        desktop: Option<Arc<layer2_core::sandbox::desktop_creation::DesktopCreationService>>,
    ) -> Arc<Self> {
        let instance = Arc::new(Self {
            sandbox,
            workspaces,
            agents,
            agent_records,
            agent_page_origin,
            profiles: PrivateProfileCreationService::new(profile_store, bounds, scanner),
            image_resolver,
            bounds,
            capacity,
            machine_sandbox_image,
            released: OnceLock::new(),
            operations,
            native_prepared,
            desktop,
            self_ref: OnceLock::new(),
            task_experience: OnceLock::new(),
            session_guidance: OnceLock::new(),
            failure_metadata_enabled: OnceLock::new(),
            repository_preflight: OnceLock::new(),
            managed_repository_preflight: OnceLock::new(),
            managed_repository_broker: OnceLock::new(),
            managed_repository_runtime_images: OnceLock::new(),
            public_repository_images: OnceLock::new(),
            public_repository_writer: OnceLock::new(),
            #[cfg(test)]
            public_repository_probe: OnceLock::new(),
            worker_slots: Arc::new(tokio::sync::Semaphore::new(crate::store::DISCOVERY_BATCH)),
            creation_wake: Arc::new(tokio::sync::Notify::new()),
            takeover_wake: Arc::new(tokio::sync::Notify::new()),
            custody: OnceLock::new(),
            tasks: LifecycleDrain::new(crate::store::DISCOVERY_BATCH + 1),
            #[cfg(test)]
            fixture_worker_finished: tokio::sync::Notify::new(),
        });
        let _ = instance.self_ref.set(Arc::downgrade(&instance));
        instance
    }

    #[cfg(test)]
    pub(crate) fn with_session_guidance(self: Arc<Self>, v4: bool, v5: bool) -> Arc<Self> {
        self.with_admission_guidance(guidance::admission_instructions(v4, v5))
    }

    pub(crate) fn with_admission_guidance(
        self: Arc<Self>,
        instructions: &'static str,
    ) -> Arc<Self> {
        self.session_guidance
            .set(instructions)
            .expect("session guidance writer is configured once before use");
        self
    }

    async fn provision(
        &self,
        caller: &Caller,
        mut input: ProvisionInput,
    ) -> Result<String, AgentLifecycleProvisioningError> {
        if input.request.sandbox_id.is_some() {
            self.prepare_existing_sandbox(caller, &mut input).await?;
        }
        if input.request.workspace_id.is_some() {
            return self.provision_in_workspace(caller, &input).await;
        }
        let ProvisionInput {
            creation_fence,
            behavior,
            first_message,
            request,
            runtime_image,
            capacity,
            limits,
            sandbox_availability,
            key,
            lease,
            existing_sandbox_id,
            existing_agent_id,
            actor,
            canary_profiles,
            repository_access_pin,
        } = input;
        let profile_started = tokio::time::Instant::now();
        let profiles = self.lifecycle_profiles(&caller.subject, &lease);
        let profile_result = profiles::create_profiles(
            profiles.as_ref(),
            caller,
            &request,
            runtime_image,
            &key,
            capacity,
            limits,
            behavior,
            sandbox_availability,
            &lease.id,
        )
        .await;
        tracing::info!(
            operation_id = %lease.id,
            phase = "profiles",
            elapsed_ms = profile_started.elapsed().as_millis(),
            success = profile_result.is_ok(),
            "inline Agent lifecycle preparation phase completed"
        );
        let (agent_revision, workspace_profile, sandbox_profile) = profile_result?;
        if let Some(expected) = canary_profiles {
            if !lifecycle_canary_profiles(
                CanaryProfiles {
                    agent: (agent_revision.profile_id.as_str(), agent_revision.revision),
                    workspace: (workspace_profile.id.as_str(), workspace_profile.revision),
                    sandbox: (sandbox_profile.id.as_str(), sandbox_profile.revision),
                },
                CanaryProfiles {
                    agent: (expected.agent.id.as_str(), expected.agent.revision),
                    workspace: (expected.workspace.id.as_str(), expected.workspace.revision),
                    sandbox: (expected.sandbox.id.as_str(), expected.sandbox.revision),
                },
            ) {
                return Err(AgentLifecycleProvisioningError::Conflict(
                    "The canary profiles do not match the admitted operation.".into(),
                ));
            }
        }
        self.progress(
            &lease,
            "sandbox_ready",
            "running",
            "Preparing the Agent Sandbox",
        )
        .await?;
        let sandbox_id = if let Some(id) = existing_sandbox_id {
            SandboxId(id)
        } else {
            let admission_started = tokio::time::Instant::now();
            let admission_result = admission::create_sandbox_with_fence(
                self.sandbox.as_ref(),
                caller,
                sandbox_profile.clone(),
                &request.name,
                &lease,
                creation_fence,
                repository_access_pin.map(|pin| pin.connection),
            )
            .await;
            tracing::info!(
                operation_id = %lease.id,
                phase = "sandbox_admission",
                elapsed_ms = admission_started.elapsed().as_millis(),
                success = admission_result.is_ok(),
                "inline Agent lifecycle preparation phase completed"
            );
            let sandbox = admission_result
                .map_err(|error| admission::sandbox_admission_error(error, &sandbox_profile))?;
            self.operations
                .mark_sandbox(&lease, sandbox.id.as_str())
                .await
                .map_err(|_| AgentLifecycleProvisioningError::Unavailable)?;
            sandbox.id
        };
        let repository_profile = behavior.uses_repository_profile();
        let native_consumed = match &self.native_prepared {
            Some(store) if repository_profile => store
                .consumed_native_prepared_for_sandbox(&sandbox_id)
                .await
                .map_err(|_| AgentLifecycleProvisioningError::Unavailable)?
                .is_some(),
            _ => false,
        };
        let early_admission = lifecycle_early_bootstrap(repository_profile, native_consumed);
        let workspace_id = if early_admission {
            self.reserve_bootstrap_workspace(
                caller,
                &sandbox_id,
                &sandbox_profile,
                &workspace_profile,
                &lease.id,
                self.child_admission_token(&lease),
            )
            .await?
        } else {
            self.wait_for_agent_workspace(caller, &sandbox_id, &lease, None)
                .await?
        };
        let (agent_id, agent_already_ready) = if let Some(id) = existing_agent_id {
            let agent = self
                .agents
                .read(caller, &AgentId(id))
                .await
                .map_err(agent_error)?;
            validate_recorded_agent(&agent, &sandbox_id, &workspace_id, &lease.id)?;
            let ready = desktop::agent_status_ready(agent.status);
            (agent.id, ready)
        } else {
            let agent = self
                .agents
                .create_lifecycle_agent(
                    caller,
                    actor.as_ref(),
                    &workspace_id,
                    CreateAgent {
                        profile: layer2_core::profiles::AgentProfileRef::new(
                            agent_revision.profile_id.clone(),
                            agent_revision.revision,
                        ),
                        title: validation::initial_title(&request),
                        first_message,
                        origin: AgentOrigin::Lifecycle {
                            operation_id: lease.id.clone(),
                        },
                    },
                    layer2_core::sandbox::FirstMessagePreparation {
                        purpose: validation::first_message_purpose(&request),
                        desktop: request.desktop,
                    },
                    self.child_admission_token(&lease),
                )
                .await
                .map_err(|error| match error {
                    layer2_core::sandbox::AgentServiceError::Connection(error) => {
                        validation::connection_error(
                            error,
                            json!({"type":"workspace", "id":workspace_id.as_str()}),
                        )
                    }
                    error => agent_error(error),
                })?;
            self.operations
                .mark_agent(&lease, agent.id.as_str())
                .await
                .map_err(|_| AgentLifecycleProvisioningError::Unavailable)?;
            let ready = desktop::agent_status_ready(agent.status);
            (agent.id, ready)
        };
        // The exact Starting Agent is durable before waiting for runtime I/O.
        // Its worker confirms the current receiver epoch before startup effects.
        // Readiness and startup effects still use the original workspace and
        // the real resolved base commit; early input is only durably queued.
        if early_admission {
            let ready_workspace = self
                .wait_for_agent_workspace(caller, &sandbox_id, &lease, Some(&workspace_id))
                .await?;
            if ready_workspace != workspace_id {
                return Err(AgentLifecycleProvisioningError::Conflict(
                    "the prepared workspace does not match the recorded Agent".into(),
                ));
            }
        }
        self.progress_pair(
            &lease,
            ("workspace_runtime", "ready", "Workspace is ready"),
            ("agent_startup", "running", "Starting your Agent"),
        )
        .await?;
        self.wait_for_prepared_agent_status(
            caller,
            &agent_id,
            &lease,
            request.desktop,
            !early_admission && agent_already_ready,
        )
        .await?;
        self.progress(&lease, "agent_startup", "ready", "Your Agent is ready")
            .await?;
        Ok(agent_id.to_string())
    }
}

#[cfg(test)]
impl InlineAgentLifecycle {
    pub(crate) async fn hold_worker_slots(&self) -> tokio::sync::OwnedSemaphorePermit {
        self.worker_slots
            .clone()
            .acquire_many_owned(crate::store::DISCOVERY_BATCH as u32)
            .await
            .unwrap()
    }

    pub(crate) async fn recover_lifecycle_for_test(&self, id: &str) {
        self.run_worker(id).await.unwrap();
    }
}

// formal: no decision — Map the exact observation refusal to the existing HTTP lifecycle error.
fn observation_error(error: readiness::ObservationError) -> AgentLifecycleProvisioningError {
    match error {
        readiness::ObservationError::Workspace(error) => workspace_error(error),
        readiness::ObservationError::Sandbox(error) => sandbox_error(error),
        readiness::ObservationError::Conflict(detail) => {
            AgentLifecycleProvisioningError::Conflict(detail)
        }
    }
}

impl InlineAgentLifecycle {
    // formal: blocked — Record the original progress with the durable lifecycle writer. | MongoDB | lifecycle_readiness::parent_wait_keeps_original_budget_and_signal_order
    pub(super) async fn progress(
        &self,
        lease: &LifecycleLease,
        phase: &str,
        status: &str,
        message: &str,
    ) -> Result<(), AgentLifecycleProvisioningError> {
        self.operations
            .record_progress(lease, phase, status, message)
            .await
            .map_err(|_| AgentLifecycleProvisioningError::Unavailable)
    }

    // formal: core — Bind the original operation lease and authenticated parent observation. | lifecycle_parent_wait::wait_for_parent_workspace
    pub(super) async fn wait_for_agent_workspace(
        &self,
        caller: &Caller,
        sandbox_id: &SandboxId,
        lease: &LifecycleLease,
        expected_workspace: Option<&layer2_core::WorkspaceId>,
    ) -> Result<layer2_core::WorkspaceId, AgentLifecycleProvisioningError> {
        wait_for_parent_workspace(&ParentReadinessEffects {
            service: self,
            caller,
            sandbox_id,
            lease,
            expected_workspace,
        })
        .await
    }

    // formal: blocked — Write the same two progress events together. | MongoDB | lifecycle_readiness::parent_wait_keeps_original_budget_and_signal_order
    pub(super) async fn progress_pair(
        &self,
        lease: &LifecycleLease,
        first: (&str, &str, &str),
        second: (&str, &str, &str),
    ) -> Result<(), AgentLifecycleProvisioningError> {
        self.operations
            .record_progress_many(lease, &[first, second])
            .await
            .map_err(|_| AgentLifecycleProvisioningError::Unavailable)
    }
}

struct ParentReadinessEffects<'a> {
    service: &'a InlineAgentLifecycle,
    caller: &'a Caller,
    sandbox_id: &'a SandboxId,
    lease: &'a LifecycleLease,
    expected_workspace: Option<&'a layer2_core::WorkspaceId>,
}

#[async_trait]
impl ParentReadinessPort for ParentReadinessEffects<'_> {
    type Error = AgentLifecycleProvisioningError;

    // formal: blocked — Read the current durable claim budget and retain its original first refusal. | MongoDB and tracing | lifecycle_readiness::parent_wait_keeps_original_budget_and_signal_order
    async fn budget(&self) -> Result<Duration, Self::Error> {
        self.service.operations.parent_ready_budget(self.lease).await.map_err(|_| {
            tracing::warn!(operation_id = %self.lease.id, "could not establish parent readiness budget");
            AgentLifecycleProvisioningError::Unavailable
        })
    }

    // formal: no decision — Borrow the original prepared-parent notification.
    fn readiness_signal(&self) -> Option<&tokio::sync::Notify> {
        self.service
            .native_prepared
            .as_ref()
            .map(|store| store.agent_parent_ready.as_ref())
    }

    // formal: no decision — Forward the authenticated parent and expected Workspace to the existing observation service.
    async fn observe(&self) -> Result<readiness::Observation, Self::Error> {
        readiness::observe(
            &self.service.sandbox,
            &self.service.workspaces,
            self.caller,
            self.sandbox_id,
            self.expected_workspace,
        )
        .await
        .map_err(observation_error)
    }

    // formal: no decision — Consume exactly that observation with the original Workspace service and Caller.
    async fn ready_workspace(
        &self,
        observation: readiness::Observation,
    ) -> Result<Option<layer2_core::WorkspaceId>, Self::Error> {
        observation
            .ready_workspace(&self.service.workspaces, self.caller)
            .await
            .map_err(workspace_error)
    }

    // formal: no decision — Publish the original Sandbox-ready and key-preparation pair.
    async fn report_sandbox_ready(&self) -> Result<(), Self::Error> {
        self.service
            .progress_pair(
                self.lease,
                ("sandbox_ready", "ready", "Agent Sandbox is ready"),
                (
                    "key_scope_ready",
                    "running",
                    "Configuring Agent key permissions",
                ),
            )
            .await
    }

    // formal: no decision — Publish the original key-ready and Workspace-preparation pair.
    async fn report_key_ready(&self) -> Result<(), Self::Error> {
        self.service
            .progress_pair(
                self.lease,
                (
                    "key_scope_ready",
                    "ready",
                    "Agent key permissions are ready",
                ),
                ("workspace_runtime", "running", "Preparing the workspace"),
            )
            .await
    }

    // formal: no decision — Project the public temporary-unavailability error tag.
    fn is_unavailable(&self, error: &Self::Error) -> bool {
        matches!(error, AgentLifecycleProvisioningError::Unavailable)
    }

    // formal: no decision — Construct the unchanged public transient failure.
    fn unavailable(&self) -> Self::Error {
        AgentLifecycleProvisioningError::Unavailable
    }

    // formal: no decision — Return the original operation id in the public timeout.
    fn readiness_timeout(&self) -> Self::Error {
        AgentLifecycleProvisioningError::ParentReadinessTimedOut {
            operation_id: self.lease.id.clone(),
        }
    }
}

#[async_trait]
impl AgentLifecycleOperationReader for InlineAgentLifecycle {
    // formal: blocked — Bind the authenticated owner, same operation and original fenced writer. | MongoDB | lifecycle_cancel_driver::cancel_unallocated | lifecycle_readiness::cancellation_requires_original_fence_and_readback
    async fn cancel_unallocated(
        &self,
        caller: &Caller,
        operation_id: &str,
    ) -> Result<AgentLifecycleOperationView, AgentLifecycleOperationReadError> {
        let operations = &self.operations;
        let owner = &caller.subject;
        let grants = (
            caller.authorization.allows(Capability::UseOwnSandboxes),
            caller.authorization.allows(Capability::CreateSandbox),
        );
        let settled = cancel_unallocated(
            grants,
            || operations.read_for_owner(owner, operation_id),
            |record| record.creation_fence.as_ref(),
            || operations.creation_terminal_settlement_enabled(),
            |record| async move { operations.cancel_fenced_creation(owner, &record).await },
            |record| {
                (
                    &record.status,
                    record.sandbox_id.as_deref(),
                    record.agent_id.as_deref(),
                )
            },
        )
        .await
        .map_err(cancellation_error)?;
        Ok(settled.view())
    }

    // formal: blocked — Read the original owner-scoped row and retain callback-before-diagnostic order. | MongoDB, URL formatting and Agent service | lifecycle_preparation_lookup, resolve_callback_url, observe_preparation_failure | lifecycle_readiness::lifecycle_receipt_preserves_original_http_edges
    async fn read(
        &self,
        caller: &Caller,
        operation_id: &str,
    ) -> Result<AgentLifecycleOperationView, AgentLifecycleOperationReadError> {
        let record = self
            .operations
            .read_for_owner(&caller.subject, operation_id)
            .await
            .map_err(|_| AgentLifecycleOperationReadError::Unavailable)?
            .ok_or(AgentLifecycleOperationReadError::NotFound)?;
        let mut view = record.view();
        view.callback_url = callback_url(
            self.agent_records.as_ref(),
            &self.agent_page_origin,
            &record.id,
            record.agent_id.as_deref(),
        )
        .await;
        if lifecycle_preparation_lookup(
            &record.status,
            record.error.as_deref(),
            &AgentLifecycleProvisioningError::Conflict(worker::PREPARATION_FAILED.into())
                .to_string(),
        ) {
            view.error = observe_preparation_failure(
                &self.agents,
                self.native_prepared
                    .as_deref()
                    .map(|store| store as &dyn layer2_core::sandbox::store::AgentLogStore),
                caller,
                record.agent_id.as_deref(),
                record.updated_at.timestamp_millis(),
            )
            .await
            .map(|detail| AgentLifecycleProvisioningError::Conflict(detail).to_string())
            .or(view.error);
        }
        Ok(view)
    }
}

#[cfg(test)]
#[path = "agent_lifecycle_preparation_diagnostic_tests.rs"]
mod preparation_diagnostic_tests;

/// Missing or Deleted Agents yield null; observation errors leave the link unknown.
// formal: core — Format the resolved Agent's original link using the configured page origin. | lifecycle_operation_driver::resolve_callback_url
pub(crate) async fn callback_url(
    store: &dyn layer2_core::sandbox::store::AgentStore,
    origin: &layer1_public::agent_page::AgentPageOrigin,
    operation_id: &str,
    agent_id: Option<&str>,
) -> Option<Option<String>> {
    resolve_callback_url(store, operation_id, agent_id, |id| origin.agent_url(id)).await
}

#[cfg(test)]
pub(crate) mod parent_wait_fixture {
    use super::*;
    use mongodb::{
        bson::{doc, DateTime, Document},
        event::{command::CommandEvent, EventHandler},
        options::ClientOptions,
        Client, Collection,
    };
    use tokio::{sync::mpsc, time};

    pub(crate) struct BudgetSample {
        pub now: DateTime,
        pub deadline: DateTime,
    }

    pub(crate) async fn client(uri: &str) -> (Client, mpsc::UnboundedReceiver<BudgetSample>) {
        let (send, receive) = mpsc::unbounded_channel();
        let mut options = ClientOptions::parse(uri).await.unwrap();
        options.command_event_handler = Some(EventHandler::callback(move |event| {
            let CommandEvent::Succeeded(event) = event else {
                return;
            };
            let Ok(row) = event.reply.get_document("value") else {
                return;
            };
            let (Ok(now), Ok(deadline)) = (
                row.get_datetime("authority_now"),
                row.get_datetime("parent_ready_deadline_at"),
            ) else {
                return;
            };
            send.send(BudgetSample {
                now: *now,
                deadline: *deadline,
            })
            .unwrap();
        }));
        (Client::with_options(options).unwrap(), receive)
    }

    pub(crate) async fn run_claim(
        service: &InlineAgentLifecycle,
        id: &str,
        receive: &mut mpsc::UnboundedReceiver<BudgetSample>,
        slice_seconds: u64,
    ) -> BudgetSample {
        let worker = service.run_worker(id);
        tokio::pin!(worker);
        let sample = tokio::select! {
            result = &mut worker => panic!("worker exited before measuring parent readiness: {result:?}"),
            sample = time::timeout(Duration::from_secs(5), receive.recv()) => sample.unwrap().unwrap(),
        };
        // Mongo server time does not advance with Tokio's test clock.
        time::pause();
        time::advance(Duration::from_secs(slice_seconds - 1)).await;
        time::resume();
        time::timeout(Duration::from_secs(3), worker)
            .await
            .expect("worker did not leave its parent wait at the claim deadline")
            .unwrap_or_else(|error| panic!("claim with a {slice_seconds}-second slice: {error}"));
        sample
    }

    pub(crate) async fn move_claim_clock(rows: &Collection<Document>, id: &str, elapsed: i64) {
        let result = rows
            .update_one(
                doc! { "_id": id, "status": "queued" },
                vec![doc! { "$set": {
                    "retry_at": "$$NOW",
                    "parent_ready_deadline_at": { "$add": ["$$NOW", 600_000_i64 - elapsed * 1000] }
                } }],
            )
            .await
            .unwrap();
        assert_eq!(result.matched_count, 1);
    }
    pub(crate) async fn submit(app: &axum::Router) -> (axum::http::StatusCode, axum::body::Bytes) {
        use axum::{
            body::{to_bytes, Body},
            http::Request,
        };
        use tower::ServiceExt;
        let request = Request::post("/api/v1/agents")
            .header("Content-Type", "application/json")
            .header("Idempotency-Key", "readiness-timeout")
            .body(Body::from(r#"{"name":"Recorded outcome"}"#))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
        (status, body)
    }
}
