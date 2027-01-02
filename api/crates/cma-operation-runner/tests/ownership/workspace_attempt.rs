use cma_operation_runner::workspace::attempt::{
    initialization_pin_budget, prepare_initialization, run_initialization, InitializationAttempt,
    InitializationPin, InitializationPort, InitializationReply, InitializationSettlement,
};
use cma_operation_runner::workspace::runtime::RuntimeReply;
use cma_runtime_wire::{
    wire::v4::{
        CommandPlan, InitializeWorkspaceFailureEvidence, InitializeWorkspacePayload,
        InitializeWorkspaceReceipt, InitializeWorkspaceRequest, InitializeWorkspaceResponse,
        PublishedWorkspace, WorkspacePlan,
    },
    WorkspaceSource,
};
use cma_sandbox_domain::lease::OpExecPhase;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Duration,
};

struct Port {
    order: Arc<Mutex<Vec<&'static str>>>,
    budgets: Mutex<VecDeque<Result<Option<Duration>, &'static str>>>,
    prepared: bool,
    refused: bool,
    pin: Result<InitializationPin<()>, &'static str>,
    timeout: bool,
    reply: Result<InitializeWorkspaceResponse, ReplyError>,
    workspace: Result<u64, &'static str>,
}

impl Port {
    fn new(budgets: impl IntoIterator<Item = Option<Duration>>) -> Self {
        Self {
            order: Arc::default(),
            budgets: Mutex::new(budgets.into_iter().map(Ok).collect()),
            prepared: false,
            refused: false,
            pin: Ok(InitializationPin::Proceed(())),
            timeout: false,
            reply: Ok(receipt(9)),
            workspace: Ok(61),
        }
    }

    fn record(&self, call: &'static str) {
        self.order.lock().unwrap().push(call);
    }
}

impl InitializationPort for Port {
    type Target = u64;
    type Reply = u64;
    type Refusal = &'static str;
    type Error = &'static str;

    fn sample_budget(&self) -> Result<Option<Duration>, Self::Error> {
        self.record("budget");
        self.budgets.lock().unwrap().pop_front().unwrap()
    }

    async fn transfer_prepared(&self) -> Result<bool, Self::Error> {
        self.record("transfer");
        Ok(self.prepared)
    }

    async fn resolve_target(&self) -> Result<Result<Self::Target, Self::Refusal>, Self::Error> {
        self.record("resolve");
        if self.refused {
            Ok(Err("receiver custody unconfirmed"))
        } else {
            Ok(Ok(41))
        }
    }

    async fn pin_target(
        &self,
        target: &Self::Target,
    ) -> Result<InitializationPin<()>, Self::Error> {
        self.record("pin");
        assert_eq!(*target, 41);
        match &self.pin {
            Ok(InitializationPin::Proceed(())) => Ok(InitializationPin::Proceed(())),
            Ok(InitializationPin::FenceExpired) => Ok(InitializationPin::FenceExpired),
            Err(error) => Err(*error),
        }
    }

    async fn send(
        &self,
        target: Self::Target,
        budget: Duration,
    ) -> Result<Option<Self::Reply>, Self::Error> {
        self.record("send");
        assert_eq!(target, 41);
        assert_eq!(budget, Duration::from_nanos(17));
        if self.timeout {
            Err("RPC timed out")
        } else {
            Ok(Some(53))
        }
    }
}

#[tokio::test]
async fn initialization_keeps_the_effect_order_and_exact_second_budget() {
    use InitializationAttempt::{
        Dispatched, FenceExpired, Prepared, TargetRefused, WaitForCleanup,
    };
    let first = Some(Duration::from_millis(2));
    let second = Some(Duration::from_nanos(17));

    let fenced = Port::new([]);
    assert!(matches!(
        prepare_initialization(&fenced, OpExecPhase::FencingRollback).await,
        Ok(WaitForCleanup)
    ));
    assert!(fenced.order.lock().unwrap().is_empty());

    let expired = Port::new([None]);
    assert!(matches!(
        prepare_initialization(&expired, OpExecPhase::Executing).await,
        Ok(FenceExpired)
    ));
    assert_eq!(*expired.order.lock().unwrap(), ["budget"]);

    let mut prepared = Port::new([first]);
    prepared.prepared = true;
    assert!(matches!(
        prepare_initialization(&prepared, OpExecPhase::Executing).await,
        Ok(Prepared)
    ));
    assert_eq!(*prepared.order.lock().unwrap(), ["budget", "transfer"]);

    let mut refused = Port::new([first]);
    refused.refused = true;
    assert!(matches!(
        prepare_initialization(&refused, OpExecPhase::Executing).await,
        Ok(TargetRefused("receiver custody unconfirmed"))
    ));
    assert_eq!(
        *refused.order.lock().unwrap(),
        ["budget", "transfer", "resolve"]
    );

    let mut stale = Port::new([first]);
    stale.pin = Err("stale target");
    assert!(matches!(
        prepare_initialization(&stale, OpExecPhase::Executing).await,
        Err("stale target")
    ));
    assert_eq!(
        *stale.order.lock().unwrap(),
        ["budget", "transfer", "resolve", "pin"]
    );

    let spent = Port::new([first, None]);
    assert!(matches!(
        prepare_initialization(&spent, OpExecPhase::Executing).await,
        Ok(FenceExpired)
    ));
    assert_eq!(
        *spent.order.lock().unwrap(),
        ["budget", "transfer", "resolve", "pin", "budget"]
    );

    for timeout in [false, true] {
        let mut port = Port::new([first, second]);
        port.timeout = timeout;
        let result = prepare_initialization(&port, OpExecPhase::Executing).await;
        if timeout {
            assert!(matches!(result, Err("RPC timed out")));
        } else {
            assert!(matches!(result, Ok(Dispatched(53))));
        }
        assert_eq!(
            *port.order.lock().unwrap(),
            ["budget", "transfer", "resolve", "pin", "budget", "send"]
        );
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ReplyError {
    Discard(InitializeWorkspaceFailureEvidence),
    Unavailable,
    Stale,
}

fn initialization_request() -> InitializeWorkspaceRequest {
    InitializeWorkspaceRequest::new(
        9,
        InitializeWorkspacePayload {
            rt_op_id: "operation-9".into(),
            workspace: WorkspacePlan {
                workspace_id: "workspace-2".into(),
                name: "checkout".into(),
                source: WorkspaceSource::Init,
                clone_depth: 1,
                repository_connection_id: None,
            },
            setup: CommandPlan {
                commands: vec![],
                timeout_seconds: 60,
                total_timeout_seconds: 60,
                output_limit_bytes: 1024,
            },
        },
    )
}

fn receipt(fence: u64) -> InitializeWorkspaceResponse {
    InitializeWorkspaceResponse::new(
        fence,
        InitializeWorkspaceReceipt {
            rt_op_id: "operation-9".into(),
            workspace: PublishedWorkspace {
                workspace_id: "workspace-2".into(),
                name: "checkout".into(),
                path: "/home/cma/checkout".into(),
                resolved_commit: "a".repeat(40),
                source_commit: None,
            },
            setup_commands: vec![],
        },
    )
}

fn discard(fence: u64) -> ReplyError {
    ReplyError::Discard(InitializeWorkspaceFailureEvidence {
        rt_op_id: "operation-9".into(),
        workspace_id: "workspace-2".into(),
        name: "checkout".into(),
        authority_fence: fence,
        reason: "fixture discard".into(),
    })
}

impl InitializationSettlement for Port {
    type Context = u64;
    type ReplyError = ReplyError;
    type Workspace = u64;

    fn observe(&self, dispatched: u64) -> InitializationReply<u64, ReplyError> {
        self.record("observe");
        assert_eq!(dispatched, 53);
        InitializationReply {
            context: 57,
            request: initialization_request(),
            reply: self.reply.clone(),
        }
    }

    fn workspace_fields(&self) -> (&str, &str, &str) {
        ("workspace-2", "checkout", "/home/cma/checkout")
    }

    fn reply_error<'a>(&self, error: &'a ReplyError) -> RuntimeReply<'a> {
        match error {
            ReplyError::Discard(proof) => RuntimeReply::Discard(proof),
            ReplyError::Unavailable => RuntimeReply::Unavailable,
            ReplyError::Stale => RuntimeReply::Stale,
        }
    }

    fn construct(&self, response: InitializeWorkspaceResponse) -> Result<u64, Self::Error> {
        self.record("construct");
        assert_eq!(response, receipt(9));
        self.workspace
    }

    fn conflict(&self) -> Self::Error {
        self.record("conflict");
        "stale reply"
    }

    async fn wait_for_cleanup(self) -> Result<(), Self::Error> {
        self.record("wait");
        Ok(())
    }

    async fn fence_expired(self) -> Result<(), Self::Error> {
        self.record("fence");
        Ok(())
    }

    async fn target_refused(self, refusal: Self::Refusal) -> Result<(), Self::Error> {
        self.record("refused");
        Err(refusal)
    }

    async fn publish_discard(self, context: u64, error: ReplyError) -> Result<(), Self::Error> {
        self.record("discard");
        assert_eq!((context, error), (57, discard(9)));
        Ok(())
    }

    async fn publish_ready(self, context: u64, workspace: u64) -> Result<(), Self::Error> {
        self.record("ready");
        assert_eq!((context, workspace), (57, 61));
        Ok(())
    }

    async fn retry_unavailable(self, context: u64, error: ReplyError) -> Result<(), Self::Error> {
        self.record("retry unavailable");
        assert_eq!(context, 57);
        assert!(error == ReplyError::Unavailable || error == discard(8));
        Ok(())
    }

    async fn retry_invalid_receipt(self, context: u64) -> Result<(), Self::Error> {
        self.record("retry invalid");
        assert_eq!(context, 57);
        Ok(())
    }
}

#[tokio::test]
async fn initialization_applies_one_settlement_after_dispatch() {
    let first = Some(Duration::from_millis(2));
    let second = Some(Duration::from_nanos(17));
    for (reply, workspace, calls, result) in [
        (Ok(receipt(9)), Ok(61), &["construct", "ready"][..], Ok(())),
        (
            Ok(receipt(9)),
            Err("corrupt construction"),
            &["construct"],
            Err("corrupt construction"),
        ),
        (Ok(receipt(8)), Ok(61), &["retry invalid"], Ok(())),
        (
            Err(discard(9)),
            Err("unused construction"),
            &["discard"],
            Ok(()),
        ),
        (
            Err(discard(8)),
            Err("unused construction"),
            &["retry unavailable"],
            Ok(()),
        ),
        (
            Err(ReplyError::Unavailable),
            Err("unused construction"),
            &["retry unavailable"],
            Ok(()),
        ),
        (
            Err(ReplyError::Stale),
            Err("unused construction"),
            &["conflict"],
            Err("stale reply"),
        ),
    ] {
        let mut port = Port::new([first, second]);
        port.reply = reply;
        port.workspace = workspace;
        let order = Arc::clone(&port.order);
        assert_eq!(
            run_initialization(port, OpExecPhase::Executing).await,
            result
        );
        let mut expected = vec![
            "budget", "transfer", "resolve", "pin", "budget", "send", "observe",
        ];
        expected.extend_from_slice(calls);
        assert_eq!(*order.lock().unwrap(), expected);
    }

    let waiting = Port::new([]);
    let order = Arc::clone(&waiting.order);
    assert_eq!(
        run_initialization(waiting, OpExecPhase::FencingRollback).await,
        Ok(())
    );
    assert_eq!(*order.lock().unwrap(), ["wait"]);

    let expired = Port::new([first, None]);
    let order = Arc::clone(&expired.order);
    assert_eq!(
        run_initialization(expired, OpExecPhase::Executing).await,
        Ok(())
    );
    assert_eq!(
        *order.lock().unwrap(),
        ["budget", "transfer", "resolve", "pin", "budget", "fence"]
    );

    let mut refused = Port::new([first]);
    refused.refused = true;
    let order = Arc::clone(&refused.order);
    assert_eq!(
        run_initialization(refused, OpExecPhase::Executing).await,
        Err("receiver custody unconfirmed")
    );
    assert_eq!(
        *order.lock().unwrap(),
        ["budget", "transfer", "resolve", "refused"]
    );

    let mut prepared = Port::new([first]);
    prepared.prepared = true;
    let order = Arc::clone(&prepared.order);
    assert_eq!(
        run_initialization(prepared, OpExecPhase::Executing).await,
        Ok(())
    );
    assert_eq!(*order.lock().unwrap(), ["budget", "transfer"]);
}

#[test]
fn initialization_request_keeps_the_admitted_kind_and_limits() {
    use cma_operation_runner::workspace::attempt::{
        initialization_request_allowed, setup_timeouts, SetupTimeouts,
    };
    use cma_sandbox_domain::{lease::MajorOpKind, status::WorkspaceStatus};

    assert!(initialization_request_allowed(
        WorkspaceStatus::Preparing,
        MajorOpKind::CreateWorkspace,
    ));
    assert!(!initialization_request_allowed(
        WorkspaceStatus::Ready,
        MajorOpKind::CreateWorkspace,
    ));
    assert!(!initialization_request_allowed(
        WorkspaceStatus::Preparing,
        MajorOpKind::RemoveWorkspace,
    ));
    assert_eq!(
        setup_timeouts(MajorOpKind::CreateWorkspace, 19, u64::MAX),
        SetupTimeouts {
            command_seconds: 19,
            total_seconds: 180
        },
    );
    assert_eq!(
        setup_timeouts(MajorOpKind::CreateWorkspace, u64::MAX, 19),
        SetupTimeouts {
            command_seconds: 180,
            total_seconds: 19
        },
    );
}

#[test]
fn inspection_retry_requires_conclusive_retirement_to_stop() {
    use cma_operation_runner::workspace::attempt::inspection_retry;
    assert!(!inspection_retry("workspace_parent_retired", false));
    assert!(inspection_retry("workspace_parent_retired", true));
    assert!(inspection_retry("workspace_dependency_unavailable", false));
    assert!(inspection_retry("workspace_parent_retired_extra", false));
}

#[tokio::test]
async fn initialization_read_failures_never_select_settlement() {
    let first = Some(Duration::from_millis(2));
    let second = Some(Duration::from_nanos(17));
    assert_eq!(
        initialization_pin_budget::<u64, &str>(Ok(Some(7))),
        Ok(InitializationPin::Proceed(7))
    );
    assert_eq!(
        initialization_pin_budget::<u64, &str>(Ok(None)),
        Ok(InitializationPin::FenceExpired)
    );
    assert_eq!(
        initialization_pin_budget::<u64, &str>(Err("invalid budget")),
        Err("invalid budget")
    );
    for (port, expected, calls) in [
        (
            {
                let port = Port::new([first, second]);
                port.budgets.lock().unwrap()[0] = Err("invalid first sample");
                port
            },
            Err("invalid first sample"),
            &["budget"][..],
        ),
        (
            {
                let port = Port::new([first, second]);
                port.budgets.lock().unwrap()[1] = Err("invalid second sample");
                port
            },
            Err("invalid second sample"),
            &["budget", "transfer", "resolve", "pin", "budget"][..],
        ),
        (
            {
                let mut port = Port::new([first, second]);
                port.pin = Err("capture observation failed");
                port
            },
            Err("capture observation failed"),
            &["budget", "transfer", "resolve", "pin"][..],
        ),
        (
            {
                let mut port = Port::new([first, second]);
                port.pin = Ok(InitializationPin::FenceExpired);
                port
            },
            Ok(()),
            &["budget", "transfer", "resolve", "pin", "fence"][..],
        ),
        (
            {
                let mut port = Port::new([first, second]);
                port.timeout = true;
                port
            },
            Err("RPC timed out"),
            &["budget", "transfer", "resolve", "pin", "budget", "send"][..],
        ),
        (
            {
                let mut port = Port::new([first, second]);
                port.workspace = Err("corrupt construction");
                port
            },
            Err("corrupt construction"),
            &[
                "budget",
                "transfer",
                "resolve",
                "pin",
                "budget",
                "send",
                "observe",
                "construct",
            ][..],
        ),
    ] {
        let recorded = Arc::clone(&port.order);
        assert_eq!(
            run_initialization(port, OpExecPhase::Executing).await,
            expected
        );
        assert_eq!(recorded.lock().unwrap().as_slice(), calls);
    }
}
