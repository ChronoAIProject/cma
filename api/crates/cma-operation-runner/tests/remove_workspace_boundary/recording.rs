use std::sync::{Arc, Mutex};
use std::time::Duration;

use cma_operation_runner::fenced_timeout::remove_workspace::{
    run_remove_workspace, RemovalClaim, RemovalResponse, RemovalRetry, RemoveWorkspacePort,
};
use cma_operation_runner::fenced_timeout::remove_workspace_rules::{
    RemovalAuthority, RemovalParent,
};
use cma_runtime_wire::wire::v4::{
    RemoveWorkspacePayload, RemoveWorkspaceReceipt, RemoveWorkspaceRequest, RemoveWorkspaceResponse,
};
use cma_runtime_wire::AgentSlot;
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind, OpExecPhase},
    status::SandboxStatus,
};
use tokio::sync::oneshot;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Call {
    ReadParent,
    Offline,
    ParentAuthority,
    Claim,
    Sample,
    Advance,
    Inspect,
    Request,
    Owner,
    Pin,
    WorkAuthority,
    Send(Duration),
    Fence,
    Retry(&'static str),
    Publish,
    Finish,
}

struct RecordingPort {
    calls: Arc<Mutex<Vec<Call>>>,
    phase: OpExecPhase,
    parents: Mutex<Vec<Option<SandboxStatus>>>,
    budgets: Mutex<Vec<Option<Duration>>>,
    offline_result: bool,
    receive: Mutex<Option<oneshot::Receiver<RemovalResponse<&'static str>>>>,
    publication: Mutex<Option<oneshot::Receiver<Result<(), &'static str>>>>,
}

impl RecordingPort {
    fn record(&self, call: Call) {
        self.calls.lock().unwrap().push(call);
    }
}

impl RemoveWorkspacePort for RecordingPort {
    type Parent = SandboxStatus;
    type Children = [&'static str; 2];
    type Runtime = &'static str;
    type Owner = u64;
    type InspectionError = &'static str;
    type ReceiveError = &'static str;
    type Error = &'static str;

    fn workspace_owner(&self) -> &str {
        "owner"
    }

    async fn read_parent(&self) -> Result<Option<Self::Parent>, Self::Error> {
        self.record(Call::ReadParent);
        Ok(self.parents.lock().unwrap().remove(0))
    }

    fn parent_fields<'a>(&self, parent: &'a Self::Parent) -> RemovalParent<'a> {
        RemovalParent {
            status: *parent,
            owner: "owner",
            capturing: false,
            archive_pending: false,
        }
    }

    fn parent_authority(&self, _: &Self::Parent) -> RemovalAuthority {
        self.record(Call::ParentAuthority);
        RemovalAuthority::Current
    }

    async fn settle_offline(&self) -> Result<bool, Self::Error> {
        self.record(Call::Offline);
        Ok(self.offline_result)
    }

    async fn read_claim(&self) -> Result<RemovalClaim, Self::Error> {
        self.record(Call::Claim);
        let mut lease = ActiveOpLease::successor(
            None,
            "numbered-operation".into(),
            MajorOpKind::RemoveWorkspace,
            "worker".into(),
            1_000,
        )
        .unwrap();
        lease.op_fence = 11;
        lease.phase = self.phase;
        assert_eq!(lease.deadline_at_ms, 181_000);
        Ok(RemovalClaim {
            lease,
            originating_fence: 7,
        })
    }

    fn sample_budget(&self, claim: &RemovalClaim) -> Option<Duration> {
        self.record(Call::Sample);
        assert_eq!(claim.lease.phase, OpExecPhase::Executing);
        self.budgets.lock().unwrap().remove(0)
    }

    async fn advance_children(
        &self,
        parent: &Self::Parent,
        claim: &RemovalClaim,
    ) -> Result<Option<Self::Children>, Self::Error> {
        self.record(Call::Advance);
        assert_eq!(*parent, SandboxStatus::Active);
        assert_eq!(claim.lease.op_id, "numbered-operation");
        Ok(Some(["agent-a", "agent-b"]))
    }

    async fn inspect(&self) -> Result<Self::Runtime, Self::InspectionError> {
        self.record(Call::Inspect);
        Ok("pinned-runtime")
    }

    fn request(
        &self,
        runtime: &Self::Runtime,
        claim: &RemovalClaim,
        children: &Self::Children,
    ) -> Result<RemoveWorkspaceRequest, Self::Error> {
        self.record(Call::Request);
        assert_eq!(*runtime, "pinned-runtime");
        assert_eq!(claim.originating_fence, 7);
        Ok(RemoveWorkspaceRequest::new(
            claim.lease.op_fence,
            RemoveWorkspacePayload {
                rt_op_id: "original-removal-key".into(),
                workspace_id: "fixture-workspace".into(),
                name: "checkout".into(),
                agent_slots: children
                    .iter()
                    .map(|name| AgentSlot(name.to_string()))
                    .collect(),
            },
        ))
    }

    async fn confirm_owner(&self, runtime: &Self::Runtime) -> Option<Self::Owner> {
        self.record(Call::Owner);
        assert_eq!(*runtime, "pinned-runtime");
        Some(17)
    }

    async fn pin_target(
        &self,
        runtime: &Self::Runtime,
        claim: &RemovalClaim,
        children: &Self::Children,
    ) -> Result<(), Self::Error> {
        self.record(Call::Pin);
        assert_eq!(*runtime, "pinned-runtime");
        assert_eq!(claim.lease.op_fence, 11);
        assert_eq!(claim.originating_fence, 7);
        assert_eq!(*children, ["agent-a", "agent-b"]);
        Ok(())
    }

    fn check_work_authority(&self) -> Result<(), Self::Error> {
        self.record(Call::WorkAuthority);
        Ok(())
    }

    async fn send(
        &self,
        owner: Self::Owner,
        runtime: &Self::Runtime,
        request: &RemoveWorkspaceRequest,
        budget: Duration,
    ) -> RemovalResponse<Self::ReceiveError> {
        self.record(Call::Send(budget));
        assert_eq!(owner, 17);
        assert_eq!(*runtime, "pinned-runtime");
        assert_eq!(request.authority_fence, 11);
        assert_eq!(request.request.rt_op_id, "original-removal-key");
        assert_eq!(request.request.workspace_id, "fixture-workspace");
        let receive = self.receive.lock().unwrap().take().unwrap();
        receive.await.unwrap()
    }

    async fn fence_expired(&self, claim: &RemovalClaim) -> Result<(), Self::Error> {
        self.record(Call::Fence);
        assert_eq!(claim.lease.op_fence, 11);
        Ok(())
    }

    async fn reschedule_pending(&self) -> Result<(), Self::Error> {
        self.record(Call::Retry("pending"));
        Ok(())
    }

    async fn retry(
        &self,
        reason: RemovalRetry<Self::InspectionError, Self::ReceiveError>,
    ) -> Result<(), Self::Error> {
        self.record(Call::Retry(match reason {
            RemovalRetry::FinalityPending => "finality",
            RemovalRetry::Unavailable(error) => error,
            _ => "unexpected retry",
        }));
        Ok(())
    }

    async fn publish(
        &self,
        runtime: &Self::Runtime,
        claim: &RemovalClaim,
    ) -> Result<(), Self::Error> {
        self.record(Call::Publish);
        assert_eq!(*runtime, "pinned-runtime");
        assert_eq!(claim.lease.op_fence, 11);
        assert_eq!(claim.originating_fence, 7);
        let publication = self.publication.lock().unwrap().take().unwrap();
        publication.await.unwrap()
    }

    fn finished(&self) {
        self.record(Call::Finish);
    }

    fn missing_parent(&self) -> Self::Error {
        "missing"
    }

    fn conflict(&self) -> Self::Error {
        "conflict"
    }
}

fn port(phase: OpExecPhase, budgets: Vec<Option<Duration>>) -> RecordingPort {
    RecordingPort {
        calls: Arc::new(Mutex::new(Vec::new())),
        phase,
        parents: Mutex::new(vec![Some(SandboxStatus::Active)]),
        budgets: Mutex::new(budgets),
        offline_result: false,
        receive: Mutex::new(None),
        publication: Mutex::new(None),
    }
}

fn reply(fence: u64) -> RemovalResponse<&'static str> {
    RemovalResponse::Receipt(RemoveWorkspaceResponse::new(
        fence,
        RemoveWorkspaceReceipt {
            rt_op_id: "original-removal-key".into(),
            workspace_id: "fixture-workspace".into(),
        },
    ))
}

#[tokio::test]
async fn dispatch_waits_for_pin_and_publishes_only_the_exact_reply() {
    let port = port(
        OpExecPhase::Executing,
        vec![Some(Duration::from_secs(11)), Some(Duration::from_secs(3))],
    );
    let calls = port.calls.clone();
    let (reply_tx, reply_rx) = oneshot::channel();
    let (publish_tx, publish_rx) = oneshot::channel();
    *port.receive.lock().unwrap() = Some(reply_rx);
    *port.publication.lock().unwrap() = Some(publish_rx);

    let worker = tokio::spawn(async move { run_remove_workspace(&port).await });
    tokio::task::yield_now().await;
    assert_eq!(
        *calls.lock().unwrap(),
        [
            Call::ReadParent,
            Call::ParentAuthority,
            Call::Claim,
            Call::Sample,
            Call::Advance,
            Call::Inspect,
            Call::Request,
            Call::Owner,
            Call::Pin,
            Call::WorkAuthority,
            Call::Sample,
            Call::Send(Duration::from_secs(3)),
        ]
    );
    assert!(!worker.is_finished());
    assert!(reply_tx.send(reply(11)).is_ok());
    tokio::task::yield_now().await;
    assert_eq!(calls.lock().unwrap().last(), Some(&Call::Publish));
    assert!(!worker.is_finished());
    assert!(publish_tx.send(Ok(())).is_ok());
    assert_eq!(worker.await.unwrap(), Ok(()));
    assert_eq!(calls.lock().unwrap()[12..], [Call::Publish, Call::Finish]);
}

#[tokio::test]
async fn unavailable_reply_rechecks_offline_and_stale_reply_does_not() {
    for (response, expected, tail) in [
        (
            RemovalResponse::Unavailable("lost reply"),
            Ok(()),
            vec![Call::ReadParent, Call::Offline, Call::Finish],
        ),
        (RemovalResponse::StaleFence, Err("conflict"), vec![]),
        (reply(7), Err("conflict"), vec![]),
    ] {
        let mut port = port(OpExecPhase::FencingRollback, vec![]);
        port.offline_result = true;
        port.parents
            .lock()
            .unwrap()
            .push(Some(SandboxStatus::Paused));
        let calls = port.calls.clone();
        let (tx, rx) = oneshot::channel();
        *port.receive.lock().unwrap() = Some(rx);
        assert!(tx.send(response).is_ok());

        assert_eq!(run_remove_workspace(&port).await, expected);
        let calls = calls.lock().unwrap();
        assert_eq!(
            calls[..10],
            [
                Call::ReadParent,
                Call::ParentAuthority,
                Call::Claim,
                Call::Advance,
                Call::Inspect,
                Call::Request,
                Call::Owner,
                Call::Pin,
                Call::WorkAuthority,
                Call::Send(Duration::from_secs(5)),
            ]
        );
        assert_eq!(calls[10..], tail);
    }
}

#[tokio::test]
async fn expired_forward_budget_fences_before_retry_and_sends_nothing() {
    for (budgets, expected) in [
        (
            vec![None],
            vec![
                Call::ReadParent,
                Call::ParentAuthority,
                Call::Claim,
                Call::Sample,
                Call::Fence,
                Call::Retry("finality"),
            ],
        ),
        (
            vec![Some(Duration::ZERO), None],
            vec![
                Call::ReadParent,
                Call::ParentAuthority,
                Call::Claim,
                Call::Sample,
                Call::Advance,
                Call::Inspect,
                Call::Request,
                Call::Owner,
                Call::Pin,
                Call::WorkAuthority,
                Call::Sample,
                Call::Fence,
                Call::Retry("finality"),
            ],
        ),
    ] {
        let port = port(OpExecPhase::Executing, budgets);
        let calls = port.calls.clone();
        assert_eq!(run_remove_workspace(&port).await, Ok(()));
        assert_eq!(*calls.lock().unwrap(), expected);
    }
}

#[tokio::test]
async fn settled_offline_parent_finishes_before_any_authority_read() {
    let mut port = port(OpExecPhase::Executing, vec![]);
    *port.parents.lock().unwrap() = vec![Some(SandboxStatus::Retired)];
    port.offline_result = true;
    let calls = port.calls.clone();
    assert_eq!(run_remove_workspace(&port).await, Ok(()));
    assert_eq!(
        *calls.lock().unwrap(),
        [Call::ReadParent, Call::Offline, Call::Finish]
    );
}
