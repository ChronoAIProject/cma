use cma_operation_runner::workspace::attempt::{
    prepare_initialization, InitializationAttempt, InitializationPort,
};
use cma_sandbox_domain::lease::OpExecPhase;
use std::{collections::VecDeque, sync::Mutex, time::Duration};

struct Port {
    order: Mutex<Vec<&'static str>>,
    budgets: Mutex<VecDeque<Option<Duration>>>,
    prepared: bool,
    refused: bool,
    pin_error: bool,
    timeout: bool,
}

impl Port {
    fn new(budgets: impl IntoIterator<Item = Option<Duration>>) -> Self {
        Self {
            order: Mutex::default(),
            budgets: Mutex::new(budgets.into_iter().collect()),
            prepared: false,
            refused: false,
            pin_error: false,
            timeout: false,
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

    fn sample_budget(&self) -> Option<Duration> {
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

    async fn pin_target(&self, target: &Self::Target) -> Result<(), Self::Error> {
        self.record("pin");
        assert_eq!(*target, 41);
        if self.pin_error {
            Err("stale target")
        } else {
            Ok(())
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
        Ok((!self.timeout).then_some(53))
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
    stale.pin_error = true;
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
            assert!(matches!(result, Ok(FenceExpired)));
        } else {
            assert!(matches!(result, Ok(Dispatched(53))));
        }
        assert_eq!(
            *port.order.lock().unwrap(),
            ["budget", "transfer", "resolve", "pin", "budget", "send"]
        );
    }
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
