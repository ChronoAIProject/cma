use cma_sandbox_ops::agent_worker::direct_open_rules::direct_open_hydration;

#[test]
fn only_an_exact_unavailable_cache_miss_requests_hydration() {
    assert!(direct_open_hydration(Some(b"unknown runtime boot-a")));
    assert!(direct_open_hydration(Some(b"unknown runtime ")));
    assert!(!direct_open_hydration(Some(b"unknown runtime")));
    assert!(!direct_open_hydration(Some(
        b"wrong: unknown runtime boot-a"
    )));
    assert!(!direct_open_hydration(None));
}

#[tokio::test]
async fn direct_open_preserves_retry_and_handoff_order() {
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
    use cma_sandbox_ops::agent_worker::{
        direct_open::{try_direct_open, DirectOpenRefusal, DirectOpenTarget},
        direct_open_rules::{direct_open_retry, DirectOpenRetry},
        support::WorkerFailure,
    };
    use layer2_core::sandbox::store::InMemorySandboxStore;
    use layer3_adapter::{
        wire::v4::{
            AgentProcessPlan, AgentResourcePlan, OpenAgentCompletePayload,
            OpenAgentCompleteReceipt, OpenAgentCompleteRequest, OpenAgentCompleteResponse,
            PreparedAgentResources, WorktreeTarget,
        },
        AdapterCapabilities, AdapterError, AgentOpenRequest, AgentSlot, ConversationChannel,
        ConversationUpdate, ResourceReading, RetainedAgentSettings, RetainedRuntimeAuthority,
        RuntimeAdoptionRequest, RuntimeHandle, RuntimeOptions, SandboxAdapter, SandboxSpec,
    };
    use std::{collections::VecDeque, sync::Mutex};

    #[derive(Clone, Copy)]
    enum FirstReply {
        Success,
        Miss,
        Refused,
        Other,
    }

    struct Recorder {
        calls: Mutex<Vec<&'static str>>,
        replies: Mutex<VecDeque<FirstReply>>,
        hydrate: bool,
        request: OpenAgentCompleteRequest,
        response: OpenAgentCompleteResponse,
    }

    #[async_trait::async_trait]
    impl SandboxAdapter for Recorder {
        fn capabilities(&self) -> AdapterCapabilities {
            AdapterCapabilities::default()
        }

        async fn open_agent_complete(
            &self,
            runtime: &RuntimeHandle,
            request: &OpenAgentCompleteRequest,
        ) -> layer3_adapter::Result<OpenAgentCompleteResponse> {
            assert_eq!(runtime.as_str(), "agent-sandbox:fixture");
            assert_eq!(request, &self.request);
            self.calls.lock().unwrap().push("open");
            match self.replies.lock().unwrap().pop_front().unwrap() {
                FirstReply::Success => Ok(self.response.clone()),
                FirstReply::Miss => {
                    Err(AdapterError::Unavailable("unknown runtime fixture".into()))
                }
                FirstReply::Refused => {
                    Err(AdapterError::Rejected("unknown runtime fixture".into()))
                }
                FirstReply::Other => Err(AdapterError::Unavailable("provider busy".into())),
            }
        }

        async fn hydrate_retained_runtime(
            &self,
            request: &RuntimeAdoptionRequest,
            boot: Option<&str>,
            _: &dyn RetainedRuntimeAuthority,
        ) -> layer3_adapter::Result<()> {
            assert_eq!(request.handle.as_str(), "agent-sandbox:fixture");
            assert_eq!(request.generation, 1);
            assert_eq!(boot, None);
            self.calls.lock().unwrap().push("hydrate");
            if self.hydrate {
                Ok(())
            } else {
                Err(AdapterError::Unavailable("hydrate refused".into()))
            }
        }

        async fn provision(&self, _: &SandboxSpec) -> layer3_adapter::Result<RuntimeHandle> {
            panic!("direct Open cannot provision")
        }
        async fn reconnect_agent(
            &self,
            _: &RuntimeHandle,
            _: u64,
            _: &AgentOpenRequest,
            _: RetainedAgentSettings,
            _: &str,
            _: tokio::sync::mpsc::Sender<ConversationUpdate>,
        ) -> layer3_adapter::Result<ConversationChannel> {
            panic!("direct Open cannot reconnect")
        }
        async fn resources(&self, _: &RuntimeHandle) -> layer3_adapter::Result<ResourceReading> {
            panic!("direct Open cannot read usage")
        }
        async fn teardown(&self, _: &RuntimeHandle) -> layer3_adapter::Result<()> {
            panic!("direct Open cannot tear down")
        }
    }

    let (mut sandbox, process) = super::runtime_authority_fixture();
    sandbox.runtime.as_mut().unwrap().runtime_id = "agent-sandbox:fixture".into();
    let agent = super::skill_cases::fixture_agent();
    let fresh = ActiveOpLease::successor(
        None,
        "startup".into(),
        MajorOpKind::StartAgent,
        "member".into(),
        1,
    )
    .unwrap();
    let successor = fresh.take_over("new-member".into(), 2).unwrap();
    let store = InMemorySandboxStore::default();
    let request = OpenAgentCompleteRequest::new(
        successor.op_fence,
        OpenAgentCompletePayload {
            rt_op_id: "open-original".into(),
            resources: AgentResourcePlan {
                agent_id: AgentSlot::new(agent.id.as_str()),
                worktree: WorktreeTarget {
                    workspace: "workspace".into(),
                    name: "tree".into(),
                },
                base: "base".into(),
                files: vec![],
                symlinks: vec![],
                skills: vec![],
            },
            launch: AgentProcessPlan {
                program: "test-open".into(),
                args: vec![],
                env: Default::default(),
            },
        },
    );
    let response = OpenAgentCompleteResponse::new(
        successor.op_fence,
        OpenAgentCompleteReceipt {
            rt_op_id: request.request.rt_op_id.clone(),
            resources: PreparedAgentResources {
                agent_id: request.request.resources.agent_id.clone(),
                worktree_path: "/workspace/tree".into(),
                branch: "branch".into(),
                base_commit: "base".into(),
                home: "/home/agent".into(),
            },
            conversation_id: "conversation".into(),
        },
    );

    use FirstReply::*;
    for (lease, first, hydrated, second, scope, confirmation, generation, expected, calls) in [
        (
            &fresh,
            Success,
            false,
            Success,
            false,
            false,
            1,
            "success",
            &["open", "observed"][..],
        ),
        (
            &successor,
            Success,
            false,
            Success,
            true,
            true,
            1,
            "success",
            &["open", "observed", "scope", "confirm"][..],
        ),
        (
            &successor,
            Success,
            false,
            Success,
            false,
            true,
            1,
            "displaced",
            &["open", "observed", "scope"][..],
        ),
        (
            &successor,
            Success,
            false,
            Success,
            true,
            false,
            1,
            "unconfirmed",
            &["open", "observed", "scope", "confirm"][..],
        ),
        (
            &successor,
            Miss,
            true,
            Success,
            true,
            true,
            1,
            "success",
            &["open", "hydrate", "open", "observed", "scope", "confirm"][..],
        ),
        (
            &successor,
            Miss,
            false,
            Success,
            true,
            true,
            1,
            "fallback",
            &["open", "hydrate"][..],
        ),
        (
            &successor,
            Miss,
            true,
            Miss,
            true,
            true,
            1,
            "fallback",
            &["open", "hydrate", "open"][..],
        ),
        (
            &successor,
            Refused,
            true,
            Success,
            true,
            true,
            1,
            "rejected",
            &["open", "observed"][..],
        ),
        (
            &successor,
            Other,
            true,
            Success,
            true,
            true,
            1,
            "unavailable",
            &["open", "observed"][..],
        ),
        (
            &successor,
            Success,
            true,
            Success,
            true,
            true,
            2,
            "fallback",
            &[][..],
        ),
    ] {
        let mut request = request.clone();
        request.authority_fence = lease.op_fence;
        let mut response = response.clone();
        response.authority_fence = lease.op_fence;
        let adapter = Recorder {
            calls: Mutex::new(vec![]),
            replies: Mutex::new(VecDeque::from([first, second])),
            hydrate: hydrated,
            request: request.clone(),
            response: response.clone(),
        };
        let observe =
            |_: tokio::time::Instant, _: &layer3_adapter::Result<OpenAgentCompleteResponse>| {
                adapter.calls.lock().unwrap().push("observed");
            };
        let current = || {
            adapter.calls.lock().unwrap().push("scope");
            scope
        };
        let confirm = async {
            adapter.calls.lock().unwrap().push("confirm");
            if confirmation {
                Ok(())
            } else {
                Err(WorkerFailure::retryable("fixture", "unconfirmed"))
            }
        };
        let output = try_direct_open(
            &adapter,
            &store,
            "test",
            DirectOpenTarget {
                agent: &agent,
                sandbox: &sandbox,
                lease,
                identity: (generation, &process.boot_id, &process.home_identity),
                request: &request,
            },
            RuntimeOptions::default(),
            observe,
            (&current, confirm),
        )
        .await;
        match expected {
            "success" => assert_eq!(output.unwrap().unwrap().unwrap(), response),
            "fallback" => assert!(output.unwrap().is_none()),
            "displaced" => assert!(matches!(output, Err(DirectOpenRefusal::Superseded))),
            "unconfirmed" => assert!(matches!(
                output,
                Err(DirectOpenRefusal::UnconfirmedInspection)
            )),
            "rejected" => assert!(
                matches!(output, Ok(Some(Err(AdapterError::Rejected(detail)))) if detail == "unknown runtime fixture")
            ),
            "unavailable" => assert!(
                matches!(output, Ok(Some(Err(AdapterError::Unavailable(detail)))) if detail == "provider busy")
            ),
            _ => unreachable!(),
        }
        assert_eq!(adapter.calls.into_inner().unwrap(), calls, "{expected}");
    }
    assert_eq!(
        direct_open_retry(true, false, None),
        DirectOpenRetry::KeepFirst
    );
}
