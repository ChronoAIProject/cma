use std::{collections::VecDeque, sync::Mutex};

use cma_operation_runner::fenced_timeout::{
    effect_deadline, phase_b_action, phase_b_budget_ms,
    provision_sandbox::{
        execute_provision_sandbox, fence_provision_allocation, ProvisionRollbackPort,
        ProvisionSandboxPort,
    },
    provision_sandbox_rules::{
        provision_allocation_action, provision_bootstrap_entry, provision_checkpoint_member,
        provision_home_inventory, provision_home_readback, provision_home_send,
        ProvisionAllocationAction, ProvisionAllocationObservation, ProvisionBootstrapAuthority,
        ProvisionCredentialSource, ProvisionHomeGrant, ProvisionHomeMode, ProvisionHomeReadback,
        ProvisionHomeRequest, ProvisionHomeSelection, ProvisionHomeSend, ProvisionJournalWrite,
    },
    PhaseBAction, PhaseBError,
};
use cma_sandbox_contract::native_pool::NativePoolMember;
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
use cma_sandbox_domain::status::SandboxStatus;
use tokio::sync::Notify;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Admission,
    Roster,
    Plan(u32),
    Bind,
    Issuer,
    Custody,
    RuntimeReady,
    Bootstrap(Option<&'static str>, &'static str, u32),
    Confirmed,
}

#[derive(Debug, PartialEq, Eq)]
enum Refusal {
    CustodyLost,
    At(Step),
}

#[derive(Default)]
struct BindingGate {
    entered: Notify,
    release: Notify,
}

struct RecordingPort<'a> {
    calls: &'a Mutex<Vec<Step>>,
    gate: Option<&'a BindingGate>,
    source: ProvisionCredentialSource,
    admitted_depth: Option<u32>,
    newly_bound: Option<&'static str>,
    fail_at: Option<Step>,
}

impl RecordingPort<'_> {
    fn record(&self, step: Step) -> Result<(), Refusal> {
        self.calls.lock().unwrap().push(step);
        if self.fail_at == Some(step) {
            Err(Refusal::At(step))
        } else {
            Ok(())
        }
    }
}

impl ProvisionSandboxPort for RecordingPort<'_> {
    type Parent = &'static str;
    type Workspace = &'static str;
    type Roster = &'static str;
    type Plan = u32;
    type Material = &'static str;
    type Bootstrapped = (Option<&'static str>, &'static str, u32);
    type Receipt = (Self::Bootstrapped, Self::Workspace, Self::Roster);
    type Error = Refusal;

    fn lost_custody(&self) -> Refusal {
        Refusal::CustodyLost
    }

    async fn admitted(&self) -> Result<(Self::Parent, Self::Workspace), Refusal> {
        self.record(Step::Admission)?;
        Ok(("admitted-parent", "admitted-workspace"))
    }

    async fn pinned_roster(&self, workspace: &Self::Workspace) -> Result<Self::Roster, Refusal> {
        assert_eq!(*workspace, "admitted-workspace");
        self.record(Step::Roster)?;
        Ok("pinned-roster")
    }

    fn clone_depth(&self, parent: &Self::Parent) -> (Option<u32>, u32) {
        assert_eq!(*parent, "admitted-parent");
        (self.admitted_depth, 42)
    }

    fn plan(&self, workspace: &Self::Workspace, clone_depth: u32) -> Result<Self::Plan, Refusal> {
        assert_eq!(*workspace, "admitted-workspace");
        self.record(Step::Plan(clone_depth))?;
        Ok(clone_depth)
    }

    async fn bind(&self, parent: &Self::Parent) -> Result<Option<Self::Parent>, Refusal> {
        assert_eq!(*parent, "admitted-parent");
        self.record(Step::Bind)?;
        if let Some(gate) = self.gate {
            gate.entered.notify_one();
            gate.release.notified().await;
        }
        Ok(self.newly_bound)
    }

    fn credential_source(&self, parent: &Self::Parent) -> ProvisionCredentialSource {
        assert_eq!(*parent, "admitted-parent");
        self.source
    }

    async fn issue_managed(&self, parent: &Self::Parent) -> Result<Self::Material, Refusal> {
        assert_eq!(*parent, "admitted-parent");
        self.record(Step::Issuer)?;
        Ok("managed-material")
    }

    async fn read_provided(&self, parent: &Self::Parent) -> Result<Self::Material, Refusal> {
        assert_eq!(*parent, "admitted-parent");
        self.record(Step::Custody)?;
        Ok("provided-material")
    }

    async fn bootstrap(
        &self,
        plan: Self::Plan,
        material: Self::Material,
        freshly_bound: Option<Self::Parent>,
    ) -> Result<Self::Bootstrapped, Refusal> {
        self.record(Step::Bootstrap(freshly_bound, material, plan))?;
        Ok((freshly_bound, material, plan))
    }

    fn runtime_and_credential_ready(&mut self) {
        self.record(Step::RuntimeReady).unwrap();
    }

    fn bootstrap_confirmed(&mut self) {
        self.record(Step::Confirmed).unwrap();
    }

    fn receipt(
        &self,
        bootstrapped: Self::Bootstrapped,
        workspace: Self::Workspace,
        roster: Self::Roster,
    ) -> Self::Receipt {
        (bootstrapped, workspace, roster)
    }
}

#[tokio::test]
async fn provision_refuses_foreign_kind_and_rollback() {
    let calls = Mutex::new(Vec::new());
    let mut port = RecordingPort {
        calls: &calls,
        gate: None,
        source: ProvisionCredentialSource::Managed,
        admitted_depth: None,
        newly_bound: None,
        fail_at: None,
    };
    for (kind, phase) in [
        (MajorOpKind::ClaimPreparedSandbox, OpExecPhase::Executing),
        (MajorOpKind::ProvisionSandbox, OpExecPhase::FencingRollback),
    ] {
        assert_eq!(
            execute_provision_sandbox(&mut port, kind, phase).await,
            Err(Refusal::CustodyLost),
        );
        assert!(calls.lock().unwrap().is_empty());
    }
}

#[test]
fn provision_closes_forward_at_the_original_deadline() {
    let admission = ActiveOpLease::successor(
        None,
        "cold-create".into(),
        MajorOpKind::ProvisionSandbox,
        "first".into(),
        1_000,
    )
    .unwrap();
    assert_eq!(admission.deadline_at_ms, 121_000);
    let deadline = effect_deadline(admission.op_kind, admission.deadline_at_ms);

    assert_eq!(phase_b_budget_ms(120_999, deadline), Some(1));
    assert_eq!(phase_b_budget_ms(121_000, deadline), None);
    let reply = || Some(Ok::<_, PhaseBError<(), ()>>("original-runtime"));
    assert_eq!(
        phase_b_action(reply(), 120_999, deadline, Some(1)),
        PhaseBAction::Publish("original-runtime"),
    );
    assert_eq!(
        phase_b_action(reply(), 121_000, deadline, Some(1)),
        PhaseBAction::Deadline,
    );
}

#[test]
fn provision_bootstrap_binds_parent_and_current_authority() {
    let original = ProvisionBootstrapAuthority {
        status: SandboxStatus::Provisioning,
        parent_sandbox: "original",
        claimed_sandbox: "original",
        sandbox_resource: true,
        kind: MajorOpKind::ProvisionSandbox,
        phase: OpExecPhase::Executing,
        operation_id: "first",
        origin_fence: 3,
        write_fence: 3,
        credential_generation: Some(1),
    };
    assert!(provision_bootstrap_entry(original));
    assert!(provision_bootstrap_entry(ProvisionBootstrapAuthority {
        write_fence: 5,
        ..original
    }));
    for changed in [
        ProvisionBootstrapAuthority {
            status: SandboxStatus::Active,
            ..original
        },
        ProvisionBootstrapAuthority {
            parent_sandbox: "replacement",
            ..original
        },
        ProvisionBootstrapAuthority {
            sandbox_resource: false,
            ..original
        },
        ProvisionBootstrapAuthority {
            kind: MajorOpKind::ClaimPreparedSandbox,
            ..original
        },
        ProvisionBootstrapAuthority {
            phase: OpExecPhase::FencingRollback,
            ..original
        },
        ProvisionBootstrapAuthority {
            operation_id: "",
            ..original
        },
        ProvisionBootstrapAuthority {
            origin_fence: 0,
            ..original
        },
        ProvisionBootstrapAuthority {
            write_fence: 2,
            ..original
        },
        ProvisionBootstrapAuthority {
            credential_generation: None,
            ..original
        },
        ProvisionBootstrapAuthority {
            credential_generation: Some(2),
            ..original
        },
    ] {
        assert!(!provision_bootstrap_entry(changed));
    }
}

#[tokio::test(start_paused = true)]
async fn provision_binds_before_acquiring_credentials() {
    use ProvisionCredentialSource::{Binding, Managed, ManagedConnection, Provided};
    use Step::*;

    for (source, acquired, material) in [
        (Managed, Issuer, "managed-material"),
        (ManagedConnection, Issuer, "managed-material"),
        (Provided, Custody, "provided-material"),
        (Binding, Custody, "provided-material"),
    ] {
        let gate = BindingGate::default();
        let calls = Mutex::new(Vec::new());
        let mut port = RecordingPort {
            calls: &calls,
            gate: Some(&gate),
            source,
            admitted_depth: Some(11),
            newly_bound: Some("new-binding"),
            fail_at: None,
        };
        let (receipt, ()) = tokio::time::timeout(std::time::Duration::from_secs(1), async {
            tokio::join!(
                execute_provision_sandbox(
                    &mut port,
                    MajorOpKind::ProvisionSandbox,
                    OpExecPhase::Executing
                ),
                async {
                    gate.entered.notified().await;
                    assert_eq!(*calls.lock().unwrap(), [Admission, Roster, Plan(11), Bind]);
                    gate.release.notify_one();
                }
            )
        })
        .await
        .unwrap();
        assert_eq!(
            receipt,
            Ok((
                (Some("new-binding"), material, 11),
                "admitted-workspace",
                "pinned-roster"
            )),
        );
        assert_eq!(
            *calls.lock().unwrap(),
            [
                Admission,
                Roster,
                Plan(11),
                Bind,
                acquired,
                RuntimeReady,
                Bootstrap(Some("new-binding"), material, 11),
                Confirmed
            ],
        );
    }
}

#[tokio::test]
async fn provision_carries_admitted_plan_into_bootstrap() {
    use Step::*;

    let calls = Mutex::new(Vec::new());
    let mut port = RecordingPort {
        calls: &calls,
        gate: None,
        source: ProvisionCredentialSource::Binding,
        admitted_depth: None,
        newly_bound: None,
        fail_at: None,
    };
    let expected = [
        Admission,
        Roster,
        Plan(42),
        Bind,
        Custody,
        RuntimeReady,
        Bootstrap(None, "provided-material", 42),
        Confirmed,
    ];
    let receipt = execute_provision_sandbox(
        &mut port,
        MajorOpKind::ProvisionSandbox,
        OpExecPhase::Executing,
    )
    .await;
    assert_eq!(
        receipt,
        Ok((
            (None, "provided-material", 42),
            "admitted-workspace",
            "pinned-roster"
        ))
    );
    assert_eq!(*calls.lock().unwrap(), expected);

    calls.lock().unwrap().clear();
    port.admitted_depth = Some(0);
    let receipt = execute_provision_sandbox(
        &mut port,
        MajorOpKind::ProvisionSandbox,
        OpExecPhase::Executing,
    )
    .await;
    assert_eq!(
        receipt,
        Ok((
            (None, "provided-material", 0),
            "admitted-workspace",
            "pinned-roster"
        ))
    );
    assert_eq!(calls.lock().unwrap()[2], Plan(0));
    port.admitted_depth = None;

    for index in [0, 1, 2, 3, 4, 6] {
        calls.lock().unwrap().clear();
        let failure = expected[index];
        port.fail_at = Some(failure);
        let refused = execute_provision_sandbox(
            &mut port,
            MajorOpKind::ProvisionSandbox,
            OpExecPhase::Executing,
        )
        .await;
        assert_eq!(refused, Err(Refusal::At(failure)));
        assert_eq!(*calls.lock().unwrap(), expected[..=index]);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RollbackCall {
    Journal,
    Detached,
    Guard,
    ConfirmLocal,
    Placement,
    Unsent,
    FenceDetached(&'static str),
    FenceGuard(&'static str),
    FenceProvider,
}

#[derive(Clone, Copy)]
enum ObservationReply {
    State(bool),
    Authority(Option<&'static str>),
    Unavailable,
}

struct RollbackRecording(Mutex<VecDeque<(RollbackCall, ObservationReply)>>);

impl RollbackRecording {
    fn next(&self, call: RollbackCall) -> ObservationReply {
        let (expected, reply) = self
            .0
            .lock()
            .unwrap()
            .pop_front()
            .expect("extra rollback effect");
        assert_eq!(call, expected);
        reply
    }

    fn state(&self, call: RollbackCall) -> Result<bool, RollbackCall> {
        match self.next(call) {
            ObservationReply::State(value) => Ok(value),
            ObservationReply::Unavailable => Err(call),
            ObservationReply::Authority(_) => panic!("unexpected authority reply"),
        }
    }

    fn authority(&self, call: RollbackCall) -> Result<Option<&'static str>, RollbackCall> {
        match self.next(call) {
            ObservationReply::Authority(value) => Ok(value),
            ObservationReply::Unavailable => Err(call),
            ObservationReply::State(_) => panic!("unexpected status reply"),
        }
    }
}

impl ProvisionRollbackPort for RollbackRecording {
    type Detached = &'static str;
    type Guard = &'static str;
    type Error = RollbackCall;

    async fn journaled(&self) -> Result<bool, RollbackCall> {
        self.state(RollbackCall::Journal)
    }

    async fn detached(&self) -> Result<Option<Self::Detached>, RollbackCall> {
        self.authority(RollbackCall::Detached)
    }

    async fn guard(&self) -> Result<Option<Self::Guard>, RollbackCall> {
        self.authority(RollbackCall::Guard)
    }

    async fn confirm_local(&self) -> Result<bool, RollbackCall> {
        self.state(RollbackCall::ConfirmLocal)
    }

    fn placement_current(&self) -> bool {
        self.state(RollbackCall::Placement).unwrap()
    }

    async fn confirm_unsent(&self) -> Result<bool, RollbackCall> {
        self.state(RollbackCall::Unsent)
    }

    async fn fence_detached(&self, detached: Self::Detached) -> Result<bool, RollbackCall> {
        self.state(RollbackCall::FenceDetached(detached))
    }

    async fn fence_guard(&self, guard: Self::Guard) -> Result<bool, RollbackCall> {
        self.state(RollbackCall::FenceGuard(guard))
    }

    async fn fence_provider(&self) -> Result<bool, RollbackCall> {
        self.state(RollbackCall::FenceProvider)
    }
}

async fn expect_rollback(
    observations: &[(RollbackCall, ObservationReply)],
    expected: Result<bool, RollbackCall>,
) {
    let port = RollbackRecording(Mutex::new(observations.iter().copied().collect()));
    assert_eq!(
        fence_provision_allocation(&port, MajorOpKind::ProvisionSandbox).await,
        expected
    );
    assert!(port.0.lock().unwrap().is_empty());
}

#[tokio::test]
async fn provision_rollback_refuses_foreign_kinds() {
    let port = RollbackRecording(Mutex::new(VecDeque::new()));
    for kind in [
        MajorOpKind::ClaimPreparedSandbox,
        MajorOpKind::RetireSandbox,
    ] {
        assert_eq!(fence_provision_allocation(&port, kind).await, Ok(false));
    }
}

#[tokio::test]
async fn provision_rollback_keeps_read_order_and_exclusive_fence() {
    use ObservationReply::{Authority, State};
    use RollbackCall::*;

    for confirmed in [false, true] {
        expect_rollback(
            &[
                (Journal, State(false)),
                (Detached, Authority(None)),
                (Guard, Authority(None)),
                (ConfirmLocal, State(confirmed)),
            ],
            Ok(confirmed),
        )
        .await;
    }
    expect_rollback(
        &[(Journal, State(true)), (Placement, State(false))],
        Ok(false),
    )
    .await;
    expect_rollback(
        &[
            (Journal, State(false)),
            (Detached, Authority(Some("initial-detached"))),
            (Placement, State(true)),
            (Unsent, State(true)),
        ],
        Ok(true),
    )
    .await;
    for confirmed in [false, true] {
        expect_rollback(
            &[
                (Journal, State(false)),
                (Detached, Authority(Some("initial-detached"))),
                (Placement, State(true)),
                (Unsent, State(false)),
                (Detached, Authority(Some("current-detached"))),
                (FenceDetached("current-detached"), State(confirmed)),
            ],
            Ok(confirmed),
        )
        .await;
        let mut guarded = vec![
            (Journal, State(false)),
            (Detached, Authority(None)),
            (Guard, Authority(Some("initial-guard"))),
            (Placement, State(true)),
            (Unsent, State(false)),
            (Detached, Authority(None)),
            (Guard, Authority(Some("current-guard"))),
            (FenceGuard("current-guard"), State(confirmed)),
        ];
        if confirmed {
            guarded.push((Placement, State(false)));
        }
        expect_rollback(&guarded, Ok(false)).await;
    }
    expect_rollback(
        &[
            (Journal, State(false)),
            (Detached, Authority(None)),
            (Guard, Authority(Some("initial-guard"))),
            (Placement, State(true)),
            (Unsent, State(false)),
            (Detached, Authority(Some("now-detached"))),
            (FenceDetached("now-detached"), State(false)),
        ],
        Ok(false),
    )
    .await;
    expect_rollback(
        &[
            (Journal, State(true)),
            (Placement, State(true)),
            (Unsent, State(false)),
            (Detached, Authority(None)),
            (Guard, Authority(None)),
            (FenceProvider, State(true)),
            (Placement, State(true)),
        ],
        Ok(true),
    )
    .await;
}

#[tokio::test]
async fn provision_rollback_stops_at_the_first_unavailable_read_or_fence() {
    use ObservationReply::{Authority, State, Unavailable};
    use RollbackCall::*;

    expect_rollback(&[(Journal, Unavailable)], Err(Journal)).await;
    expect_rollback(
        &[(Journal, State(false)), (Detached, Unavailable)],
        Err(Detached),
    )
    .await;
    expect_rollback(
        &[
            (Journal, State(true)),
            (Placement, State(true)),
            (Unsent, State(false)),
            (Detached, Authority(None)),
            (Guard, Unavailable),
        ],
        Err(Guard),
    )
    .await;
    expect_rollback(
        &[
            (Journal, State(true)),
            (Placement, State(true)),
            (Unsent, State(false)),
            (Detached, Authority(Some("current-detached"))),
            (FenceDetached("current-detached"), Unavailable),
        ],
        Err(FenceDetached("current-detached")),
    )
    .await;
}

#[tokio::test]
async fn provision_rollback_requires_a_fresh_positive_provider_result() {
    use ObservationReply::{Authority, State, Unavailable};
    use RollbackCall::*;

    let prefix = [
        (Journal, State(true)),
        (Placement, State(true)),
        (Unsent, State(false)),
        (Detached, Authority(None)),
        (Guard, Authority(None)),
    ];
    for (provider_reply, expected) in [(Unavailable, Err(FenceProvider)), (State(false), Ok(false))]
    {
        let steps = [prefix.as_slice(), &[(FenceProvider, provider_reply)]].concat();
        expect_rollback(&steps, expected).await;
    }
    let steps = [
        prefix.as_slice(),
        &[(FenceProvider, State(true)), (Placement, State(true))],
    ]
    .concat();
    expect_rollback(&steps, Ok(true)).await;
}

const ADMITTED_HOME: ProvisionHomeRequest<'_> = ProvisionHomeRequest {
    sandbox: "sandbox",
    volume: "volume",
    mode: ProvisionHomeMode::LegacySnapshot,
    storage_class: "storage-class",
    capacity_gib: 16,
    template_name: "template",
    template_generation: "template-generation",
    scope: Some("scope"),
};

#[test]
fn provision_home_inventory_requires_one_exact_row() {
    use ProvisionHomeSelection::{Duplicate, Missing, Unique};
    let target = ADMITTED_HOME;
    let old_volume = ProvisionHomeRequest {
        volume: "old",
        ..target
    };
    let foreign_sandbox = ProvisionHomeRequest {
        sandbox: "foreign",
        ..target
    };
    assert_eq!(provision_home_inventory(target, &[]), Missing);
    assert_eq!(
        provision_home_inventory(target, &[old_volume, foreign_sandbox]),
        Missing
    );
    assert_eq!(
        provision_home_inventory(target, &[foreign_sandbox, target, old_volume]),
        Unique(1)
    );
    assert_eq!(
        provision_home_inventory(target, &[target, old_volume, target]),
        Duplicate
    );
}

#[test]
fn provision_home_readback_requires_the_complete_request() {
    use ProvisionHomeReadback::{Conflict, Missing, Validate};
    let target = ADMITTED_HOME;
    let foreign = ProvisionHomeRequest {
        sandbox: "foreign",
        ..target
    };
    assert_eq!(provision_home_readback(target, &[foreign]), Missing);
    assert_eq!(
        provision_home_readback(target, &[foreign, target]),
        Validate(1)
    );
    assert_eq!(
        provision_home_readback(target, &[target, foreign, target]),
        Conflict
    );
    for different in [
        ProvisionHomeRequest {
            mode: ProvisionHomeMode::NativeVctEmptyV1,
            ..target
        },
        ProvisionHomeRequest {
            storage_class: "another-class",
            ..target
        },
        ProvisionHomeRequest {
            capacity_gib: 17,
            ..target
        },
        ProvisionHomeRequest {
            template_name: "another-template",
            ..target
        },
        ProvisionHomeRequest {
            template_generation: "replacement",
            ..target
        },
        ProvisionHomeRequest {
            scope: None,
            ..target
        },
        ProvisionHomeRequest {
            scope: Some("another-scope"),
            ..target
        },
    ] {
        assert_eq!(
            provision_home_readback(target, &[foreign, different]),
            Conflict
        );
    }
}

#[test]
fn provision_checkpoint_requires_name_and_uid_on_one_member() {
    let original = ("member", "uid");
    let member = |name: &str, uid: &str| NativePoolMember {
        name: name.into(),
        uid: uid.into(),
        pvc_uid: None,
    };
    let decoys = [
        member("another-member", "uid"),
        member("member", "another-uid"),
    ];
    assert!(!provision_checkpoint_member(original, &[]));
    assert!(!provision_checkpoint_member(original, &decoys));
    assert!(provision_checkpoint_member(
        original,
        &[
            decoys[0].clone(),
            member("member", "uid"),
            decoys[1].clone()
        ]
    ));
}

#[test]
fn provision_allocation_route_preserves_the_original_preview() {
    use ProvisionAllocationAction as Action;
    use ProvisionAllocationObservation as Observation;
    let route = provision_allocation_action::<&str, &str>;
    assert!(matches!(
        route(Observation::RuntimeBound(true)),
        Action::ReuseBound
    ));
    assert!(matches!(
        route(Observation::RuntimeBound(false)),
        Action::CheckPlacement
    ));
    assert!(matches!(
        route(Observation::Placement(Ok(()))),
        Action::ReadJournal
    ));
    assert!(matches!(
        route(Observation::Placement(Err("stale"))),
        Action::Refuse("stale")
    ));
    assert!(matches!(
        route(Observation::Journal(Ok(true), false)),
        Action::BeginJournal(None)
    ));
    assert!(matches!(
        route(Observation::Journal(Ok(true), true)),
        Action::BeginJournal(None)
    ));
    assert!(matches!(
        route(Observation::Journal(Ok(false), false)),
        Action::Preview
    ));
    assert!(matches!(
        route(Observation::Journal(Ok(false), true)),
        Action::ConfirmPlain(None)
    ));
    assert!(matches!(
        route(Observation::Preview(Ok(("original-release", true)))),
        Action::BeginJournal(Some("original-release"))
    ));
    assert!(matches!(
        route(Observation::Preview(Ok(("original-release", false)))),
        Action::ConfirmPlain(Some("original-release"))
    ));
    assert!(matches!(
        route(Observation::JournalWrite(
            Some("original-release"),
            ProvisionJournalWrite::Refused
        )),
        Action::ConfirmPlain(Some("original-release"))
    ));
    assert!(matches!(
        route(Observation::JournalWrite(
            Some("original-release"),
            ProvisionJournalWrite::Applied
        )),
        Action::BindJournaled(Some("original-release"))
    ));
    assert!(matches!(
        route(Observation::JournalWrite(
            Some("original-release"),
            ProvisionJournalWrite::Unavailable("lost-reply")
        )),
        Action::Refuse("lost-reply")
    ));
    assert!(matches!(
        route(Observation::PlainWrite(Some("original-release"), Ok(()))),
        Action::BindPlain(Some("original-release"))
    ));
    assert!(matches!(
        route(Observation::PlainWrite(
            Some("original-release"),
            Err("lost-reply")
        )),
        Action::Refuse("lost-reply")
    ));
}

#[test]
fn provision_home_send_requires_this_invocations_fresh_grant() {
    use ProvisionHomeGrant as Grant;
    use ProvisionHomeSend as Send;
    let send = provision_home_send::<&str, &str, &str>;
    assert!(matches!(
        send("original-plan", Ok(Some(Grant::First))),
        Send::Finish("original-plan")
    ));
    assert!(matches!(
        send("original-plan", Ok(Some(Grant::Observe))),
        Send::Observe("original-plan")
    ));
    assert!(matches!(
        send("original-plan", Ok(Some(Grant::Accepted("original-ack")))),
        Send::ReadAcknowledged("original-plan", "original-ack")
    ));
    assert!(matches!(send("original-plan", Ok(None)), Send::CustodyLost));
    assert!(matches!(
        send("original-plan", Err("uncertain-write")),
        Send::Refuse("uncertain-write")
    ));
}
