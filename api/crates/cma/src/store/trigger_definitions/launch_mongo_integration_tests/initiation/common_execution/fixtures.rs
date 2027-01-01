use layer2_core::sandbox::agent_io::TriggerFirstMessagePolicy as _;
use super::*;

pub(super) struct Accepted {
    pub f: Fixture,
    pub launch: Launch,
    pub request: AgentAdmission,
    pub agent: Agent,
    pub command: AdmittedAgentCommand,
}
impl Accepted {
    pub async fn new() -> Self {
        let (f, launch, request) = pending().await;
        let created = f
            .resources
            .admit_agent_with_trigger_initiator(
                request.clone(),
                launch.initiation.clone().unwrap(),
                false,
            )
            .await
            .unwrap();
        let agent = created.creation().agent.clone();
        let binding = agent
            .conversation
            .first_message
            .as_ref()
            .unwrap()
            .common_binding
            .as_ref()
            .unwrap();
        let receipt = binding.receipt().clone();
        let launch = f
            .seed
            .store
            .launch(&launch.id, &launch.owner)
            .await
            .unwrap()
            .unwrap();
        binding.require_launch(&launch).unwrap();
        let agent = f
            .publish_trigger_startup(&agent, "common-trigger-conversation", Some(&receipt))
            .await;
        let command = f
            .resources
            .get_command(&receipt.envelope.command_id)
            .await
            .unwrap()
            .unwrap();
        Self {
            f,
            launch,
            request,
            agent,
            command,
        }
    }
    pub async fn claim(&self) -> AdmittedAgentCommand {
        self.f
            .resources
            .claim_next_command(CommandClaimRequest {
                agent_id: self.agent.id.clone(),
                holder: "common-worker".into(),
                now: layer2_core::now_rfc3339(),
                expires_at: expiry(),
            })
            .await
            .unwrap()
            .unwrap()
    }
    pub async fn current_agent(&self) -> Agent {
        self.f
            .resources
            .get_agent(&self.agent.id)
            .await
            .unwrap()
            .unwrap()
    }
    pub async fn current_command(&self) -> AdmittedAgentCommand {
        self.f
            .resources
            .reconcile_command(&self.command.receipt.envelope.command_id)
            .await
            .unwrap()
    }
}

impl Fixture {
    pub(in crate::store) async fn publish_trigger_startup(
        &self,
        agent: &Agent,
        conversation_id: &str,
        expected_command: Option<&AdmissionReceipt>,
    ) -> Agent {
        use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
        use layer2_core::sandbox::store::{
            AgentStartupPublication, AgentStartupReady, AgentWorkDiscovery, AgentWorkerStore,
            SandboxStore, StartupWorkFilter,
        };
        use layer3_adapter::wire::v4::{
            AgentProcessPlan, AgentResourcePlan, MutationProvenance, OpenAgentCompletePayload,
            RuntimeIdentity, WorktreeTarget,
        };
        let mut sandbox = self
            .resources
            .get_sandbox(&agent.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        let now = std::time::SystemTime::now();
        let at = layer2_core::rfc3339_at(now);
        let original_runtime = sandbox.runtime.clone();
        let original_high_water = sandbox.lifecycle.runtime_generation_high_water;
        let runtime = sandbox.runtime.get_or_insert_with(|| RuntimeBinding {
            boot_id: None,
            runtime_id: "trigger-fixture-runtime".into(),
            runtime_version: "fixture".into(),
            provision_generation: None,
            bound_at: at.clone(),
        });
        runtime.boot_id.get_or_insert_with(|| "c".repeat(32));
        let generation = *runtime
            .provision_generation
            .get_or_insert(original_high_water.max(1));
        sandbox.lifecycle.runtime_generation_high_water = original_high_water.max(generation);
        let needs_home = sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .is_none();
        if needs_home {
            use crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home;
            sandbox.lifecycle.home = Some(Box::new(native_home(&sandbox.id)));
        }
        if needs_home || sandbox.runtime != original_runtime || generation > original_high_water {
            let revision = sandbox.revision;
            sandbox.revision += 1;
            self.resources
                .save_sandbox(revision, sandbox)
                .await
                .unwrap();
        }
        let bucket = [layer2_core::sandbox_shard_id(agent.sandbox_id.as_str())];
        let scope = WorkScope {
            member_instance_id: "trigger-startup-fixture",
            protocol: PROTOCOL_VERSION,
            buckets: &bucket,
            placement_revision: 1,
        };
        let holds = Default::default();
        let page = self
            .resources
            .due_in(
                &scope,
                now,
                None,
                16,
                AgentWorkDiscovery::new(&holds, StartupWorkFilter::All),
            )
            .await
            .unwrap();
        let candidate = page
            .candidates
            .iter()
            .find(|candidate| candidate.id == agent.id)
            .unwrap();
        let claim = self
            .resources
            .claim_in(&scope, candidate, now, None)
            .await
            .map_err(|error| error.store_error)
            .unwrap()
            .unwrap();
        assert_eq!(claim.first_command.as_ref(), expected_command);
        if let Some(receipt) = expected_command {
            let row = self
                .resources
                .agent_commands
                .find_one(doc! {"_id": receipt.envelope.command_id.as_str()})
                .await
                .unwrap()
                .unwrap();
            assert_eq!(row.get_str("status").unwrap(), "pending_startup");
            assert!(self
                .resources
                .claim_next_command(CommandClaimRequest {
                    agent_id: agent.id.clone(),
                    holder: "before-trigger-ready".into(),
                    now: at.clone(),
                    expires_at: layer2_core::rfc3339_at(now + std::time::Duration::from_secs(60)),
                })
                .await
                .unwrap()
                .is_none());
        }
        let effect_key = claim
            .lease
            .effect_keys(claim.agent.id.as_str())
            .supervisor_operation_key("open_agent_complete");
        let base_commit = claim.workspace.resolved_commit.clone().unwrap();
        let payload = OpenAgentCompletePayload {
            rt_op_id: effect_key.to_string(),
            resources: AgentResourcePlan {
                agent_id: layer3_adapter::AgentSlot(claim.agent.id.to_string()),
                worktree: WorktreeTarget {
                    workspace: claim.workspace.name.clone(),
                    name: claim.worktree.name.clone(),
                },
                base: base_commit.clone(),
                files: vec![],
                symlinks: vec![],
                skills: vec![],
            },
            launch: AgentProcessPlan {
                program: "fixture-agent".into(),
                args: vec![],
                env: Default::default(),
            },
        };
        let runtime = claim.sandbox.runtime.as_ref().unwrap();
        let provenance = MutationProvenance {
            originating_fence: claim.lease.originating_fence(),
            runtime: RuntimeIdentity {
                sandbox_id: claim.sandbox.id.to_string(),
                generation: runtime.provision_generation.unwrap(),
                home_identity: claim
                    .sandbox
                    .lifecycle
                    .home
                    .as_ref()
                    .unwrap()
                    .attachment()
                    .unwrap()
                    .identity()
                    .unwrap(),
                boot_id: runtime.boot_id.clone().unwrap(),
            },
            workspace_id: Some(claim.workspace.id.to_string()),
        };
        let pinned = self
            .resources
            .agents
            .update_one(
                doc! {"_id": claim.agent.id.as_str(), "op_lease.op_id": &claim.lease.op_id},
                doc! {"$set": {
                    "startup_open_payload": mongodb::bson::serialize_to_document(&payload).unwrap(),
                    "startup_open_provenance": mongodb::bson::serialize_to_document(&provenance).unwrap(),
                }},
            )
            .await
            .unwrap();
        assert_eq!(pinned.matched_count, 1);
        let proof = AgentStartupReady {
            agent_id: claim.agent.id.clone(),
            effect_key: effect_key.to_string(),
            open_request_sha256: layer2_core::profiles::content_digest(&payload).unwrap(),
            authority_fence: claim.lease.op_fence,
            runtime_generation: 1,
            conversation_id: conversation_id.into(),
            worktree_path: claim.worktree.path.clone(),
            worktree_branch: format!("cma/{}-{effect_key}", claim.worktree.name),
            worktree_base_commit: base_commit,
        };
        assert_eq!(
            self.resources
                .publish_startup_ready(&claim, &proof, &at)
                .await
                .unwrap(),
            AgentStartupPublication::Committed,
        );
        let published = self.resources.get_agent(&agent.id).await.unwrap().unwrap();
        assert_eq!(published.status, AgentStatus::Ready);
        assert_eq!(
            published.conversation.conversation_id.as_deref(),
            Some(conversation_id)
        );
        if let Some(receipt) = expected_command {
            let queued = self
                .resources
                .get_command(&receipt.envelope.command_id)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(queued.status, AgentResponseStatus::Queued);
            assert_eq!(&queued.receipt, receipt);
        }
        published
    }
}

pub(super) async fn pending() -> (Fixture, Launch, AgentAdmission) {
    let mut f = Fixture::new(false).await;
    f.service = f.service.with_common_first_messages(true);
    let launch = f
        .ready_for_agent(f.launch("common-first-command").await)
        .await;
    let mut request = f.admission(&launch).await;
    request.first_message = Some(
        FirstMessageRecord::new(
            request.creation_key.clone(),
            "Inspect the accepted project.",
            request.event_at.clone(),
        )
        .unwrap(),
    );
    (f, launch, request)
}

pub(super) fn expiry() -> String {
    layer2_core::rfc3339_at(std::time::SystemTime::now() + std::time::Duration::from_secs(60))
}

pub(super) struct Runtime {
    sender: layer3_adapter::ConversationInputSender,
    resolves: AtomicUsize,
    prewrite: bool,
    pub sends: Arc<AtomicUsize>,
}
impl Runtime {
    pub fn new(prewrite: bool, ambiguous: bool) -> Arc<Self> {
        let sends = Arc::new(AtomicUsize::new(0));
        let count = sends.clone();
        let sender = layer3_adapter::ConversationInputSender::spawn(4, move |_| {
            count.fetch_add(1, Ordering::SeqCst);
            async move {
                if ambiguous {
                    Err(layer3_adapter::AdapterError::Rejected(
                        "receipt lost after writer invocation".into(),
                    ))
                } else {
                    Ok(())
                }
            }
        });
        Arc::new(Self {
            sender,
            resolves: AtomicUsize::new(0),
            prewrite,
            sends,
        })
    }
}
#[async_trait::async_trait]
impl AgentRuntimeRegistry for Runtime {
    async fn resolve(
        &self,
        _: &AgentRuntimeTarget,
    ) -> Result<AgentRuntimeConnection, AgentRuntimeError> {
        if self.prewrite && self.resolves.fetch_add(1, Ordering::SeqCst) > 0 {
            return Err(AgentRuntimeError::Unavailable(
                "runtime disappeared before writer admission".into(),
            ));
        }
        Ok(AgentRuntimeConnection {
            capabilities: RuntimeCapabilities::new([RuntimeCapability::Conversation]),
            input: self.sender.clone(),
        })
    }
    async fn fence(&self, _: &layer2_core::AgentId, _: u64) -> Result<(), AgentRuntimeError> {
        panic!("initial input cannot retire runtime")
    }
}
