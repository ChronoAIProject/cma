use super::*;
use crate::{
    hosted::{HostedMutation, HostedMutationReceipt},
    provider::ProviderSandboxRequest,
    wire::{FencedReceipt, FencedRequest, RequestFrame, ResponseFrame},
    AdapterError, Result,
};
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Default)]
struct BatchBackend {
    memory: InMemoryHostedBackend,
    corrupt: AtomicUsize,
    calls: AtomicUsize,
}

#[async_trait::async_trait]
impl HostedBackend for BatchBackend {
    async fn provision(&self, request: ProviderSandboxRequest) -> Result<RuntimeHandle> {
        self.memory.provision(request).await
    }

    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> Result<ResponseFrame> {
        self.memory.exchange(handle, request).await
    }

    async fn exchange_mutation(
        &self,
        _: &RuntimeHandle,
        mutation: &HostedMutation,
    ) -> Result<HostedMutationReceipt> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let HostedMutation::PrepareResources(requested) = mutation else {
            panic!("preparation dispatched an unexpected mutation");
        };
        assert_eq!(requested, &request());
        let mut reply = received(requested);
        match self.corrupt.load(Ordering::SeqCst) {
            0 => {}
            1 => reply.authority_fence += 1,
            2 => reply.receipt.rt_op_id = "b".repeat(64),
            3 => reply.receipt.resources.worktree_path.push('x'),
            4 => reply.receipt.resources.branch.push('x'),
            5 => reply.receipt.resources.base_commit = "invalid".into(),
            6 => reply.receipt.resources.agent_id = AgentSlot::new("other"),
            7 => reply.receipt.resources.home.push('x'),
            8 => reply.receipt.conversation_id = "unexpected-conversation".into(),
            9 => reply.receipt.output_stream_id = uuid::Uuid::nil(),
            10 => return Err(AdapterError::StaleFence { current_fence: 8 }),
            _ => unreachable!(),
        }
        Ok(HostedMutationReceipt::PrepareResources(reply))
    }

    async fn teardown(&self, _: &RuntimeHandle) -> Result<()> {
        panic!("preparation cannot delete a runtime")
    }
}

async fn fixture() -> (CodexAdapter, Arc<BatchBackend>, RuntimeHandle) {
    let backend = Arc::new(BatchBackend::default());
    let adapter = CodexAdapter::new(backend.clone(), CodexSandboxSpec::default());
    let handle = adapter
        .provision(&SandboxSpec {
            sandbox_id: "sandbox-test".into(),
            ..SandboxSpec::default()
        })
        .await
        .unwrap();
    (adapter, backend, handle)
}

fn request() -> v4::PrepareAgentResourcesRequest {
    FencedRequest::new_v4(
        7,
        v4::PrepareAgentResourcesPayload {
            rt_op_id: "a".repeat(64),
            credential: v4::CredentialPlan {
                value: crate::RuntimeCredential::new("fixture-only"),
                custody_generation: Some(1),
                github_route: None,
            },
            resources: v4::AgentResourcePlan {
                agent_id: AgentSlot::new("agent-7"),
                worktree: v4::WorktreeTarget {
                    workspace: "repo".into(),
                    name: "wt-7".into(),
                },
                base: "a".repeat(40),
                files: Vec::new(),
                symlinks: Vec::new(),
                skills: Vec::new(),
            },
            conversation_id: "retained-conversation".into(),
            launch: v4::AgentProcessPlan {
                program: BRIDGE_PROGRAM.into(),
                args: Vec::new(),
                env: Default::default(),
            },
        },
        v4::MutationProvenance {
            originating_fence: 7,
            runtime: v4::RuntimeIdentity {
                sandbox_id: "sandbox-test".into(),
                generation: 1,
                home_identity: "a".repeat(43),
                boot_id: "b".repeat(32),
            },
            workspace_id: Some("workspace-test".into()),
        },
    )
}

fn received(request: &v4::PrepareAgentResourcesRequest) -> v4::PrepareAgentResourcesResponse {
    FencedReceipt::new(
        request.authority_fence,
        v4::PrepareAgentResourcesReceipt {
            rt_op_id: request.request.rt_op_id.clone(),
            conversation_id: request.request.conversation_id.clone(),
            output_stream_id: uuid::Uuid::from_u128(0x12345678_1234_4234_8234_123456789abc),
            resources: v4::PreparedAgentResources {
                worktree_path: "/home/cma/repo/.worktrees/wt-7".into(),
                branch: format!("cma/wt-7-{}", "c".repeat(64)),
                base_commit: "a".repeat(40),
                home: "/home/cma/.cma/agents/agent-7/home".into(),
                agent_id: AgentSlot::new("agent-7"),
            },
        },
    )
}

#[test]
fn open_agent_plan_renders_the_admitted_home_and_worktree() {
    let worktree = v4::WorktreeTarget {
        workspace: "repo".into(),
        name: "wt-7".into(),
    };
    let base = "a".repeat(40);
    let config = CodexConfig::default();
    let request = AgentHomeRequest::new(
        "b".repeat(64),
        crate::RuntimeOptions {
            slot: AgentSlot::new("agent-7"),
            working_directory: "/home/cma/repo/.worktrees/wt-7".into(),
            home_directory: "/home/cma/.cma/agents/agent-7/home".into(),
            ..Default::default()
        },
        "Fixture guidance",
        Vec::new(),
    );

    let plan = render_open_agent_plan(&request, worktree.clone(), base.clone(), &config).unwrap();
    let expected_home = render_agent_home(&request, &config).unwrap();
    let expected_launch = render_launch(&AgentOpenRequest::new(
        request.operation_id.as_str(),
        request.options.clone(),
        None,
    ))
    .unwrap();
    assert_eq!(plan.rt_op_id, request.operation_id);
    assert_eq!(plan.resources.agent_id, request.options.slot);
    assert_eq!(plan.resources.worktree, worktree);
    assert_eq!(plan.resources.base, base);
    assert_eq!(plan.resources.files, expected_home.files);
    assert_eq!(plan.resources.symlinks, expected_home.symlinks);
    assert_eq!(plan.resources.skills, expected_home.skills);
    assert_eq!(plan.launch.program, expected_launch.program);
    assert_eq!(plan.launch.args, expected_launch.args);
    assert_eq!(plan.launch.env, expected_launch.env);

    let wrong_worktree = v4::WorktreeTarget {
        name: "wt-8".into(),
        ..worktree.clone()
    };
    assert!(matches!(
        render_open_agent_plan(&request, wrong_worktree, base.clone(), &config),
        Err(AdapterError::Rejected(_))
    ));
    let mut wrong_operation = request.clone();
    wrong_operation.operation_id = "B".repeat(64);
    assert!(matches!(
        render_open_agent_plan(&wrong_operation, worktree.clone(), base.clone(), &config),
        Err(AdapterError::Rejected(_))
    ));
    let mut changed_request = request;
    changed_request.system_prompt.push('!');
    assert!(matches!(
        render_open_agent_plan(&changed_request, worktree, base, &config),
        Err(AdapterError::Rejected(_))
    ));
}

#[tokio::test]
async fn resource_batch_outer_adapter_validates_each_receipt_without_resending() {
    let (adapter, backend, handle) = fixture().await;
    let request = request();
    let expected = received(&request);
    assert_eq!(
        adapter
            .prepare_agent_resources(&handle, &request)
            .await
            .unwrap(),
        expected
    );
    assert_eq!(backend.calls.load(Ordering::SeqCst), 1);
    for corrupt in 1..=9 {
        backend.corrupt.store(corrupt, Ordering::SeqCst);
        let result = adapter.prepare_agent_resources(&handle, &request).await;
        assert!(
            matches!(result, Err(AdapterError::Rejected(_))),
            "corruption {corrupt}"
        );
        assert_eq!(backend.calls.load(Ordering::SeqCst), corrupt + 1);
    }

    backend.corrupt.store(10, Ordering::SeqCst);
    assert_eq!(
        adapter.prepare_agent_resources(&handle, &request).await,
        Err(AdapterError::StaleFence { current_fence: 8 })
    );
    assert_eq!(backend.calls.load(Ordering::SeqCst), 11);
}

#[tokio::test]
async fn resource_batch_invalid_identity_or_worktree_never_reaches_runtime() {
    let (adapter, backend, handle) = fixture().await;
    let original = request();
    for invalid in 0..4 {
        let mut request = original.clone();
        match invalid {
            0 => request.authority_fence = 0,
            1 => request.request.rt_op_id = "invalid".into(),
            2 => request.request.resources.agent_id = AgentSlot::new("../other"),
            3 => request.request.resources.worktree.name = "../other".into(),
            _ => unreachable!(),
        }
        assert!(matches!(
            adapter.prepare_agent_resources(&handle, &request).await,
            Err(AdapterError::Rejected(_))
        ));
        assert_eq!(backend.calls.load(Ordering::SeqCst), 0);
    }
}
