use std::{collections::VecDeque, sync::Mutex};

use cma_operation_runner::fenced_timeout::{
    effect_deadline, phase_b_action, phase_b_budget_ms,
    provision_sandbox::{
        execute_provision_sandbox, fence_provision_allocation, ProvisionRollbackFinality,
        ProvisionRollbackPort, ProvisionSandboxPort,
    },
    provision_sandbox_rules::{
        provision_allocation_action, provision_bootstrap_entry, provision_checkpoint_member,
        provision_home_inventory, provision_home_readback, provision_home_send,
        provision_runtime_boot, ProvisionAllocationAction, ProvisionAllocationObservation,
        ProvisionBootstrapAuthority, ProvisionCredentialSource, ProvisionHomeGrant,
        ProvisionHomeMode, ProvisionHomeReadback, ProvisionHomeRequest, ProvisionHomeSelection,
        ProvisionHomeSend, ProvisionJournalWrite,
    },
    PhaseBAction, PhaseBError,
};
use cma_sandbox_contract::native_pool::NativePoolMember;
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
use cma_sandbox_domain::runtime_binding::RuntimeBinding;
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
    type Checkpoint = Option<&'static str>;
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

    async fn fence_detached(
        &self,
        detached: Self::Detached,
    ) -> Result<Option<Self::Checkpoint>, RollbackCall> {
        self.authority(RollbackCall::FenceDetached(detached))
            .map(|checkpoint| checkpoint.map(Some))
    }

    async fn fence_guard(&self, guard: Self::Guard) -> Result<bool, RollbackCall> {
        self.state(RollbackCall::FenceGuard(guard))
    }

    async fn fence_provider(&self) -> Result<Option<Self::Checkpoint>, RollbackCall> {
        match self.next(RollbackCall::FenceProvider) {
            ObservationReply::State(finality) => Ok(finality.then_some(None)),
            ObservationReply::Authority(checkpoint) => Ok(checkpoint.map(Some)),
            ObservationReply::Unavailable => Err(RollbackCall::FenceProvider),
        }
    }
}

async fn expect_rollback(
    observations: &[(RollbackCall, ObservationReply)],
    expected: Result<Option<ProvisionRollbackFinality<Option<&'static str>>>, RollbackCall>,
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
        assert_eq!(fence_provision_allocation(&port, kind).await, Ok(None));
    }
}

#[tokio::test]
async fn provision_rollback_keeps_read_order_and_exclusive_fence() {
    use ObservationReply::{Authority, State};
    use ProvisionRollbackFinality::{Local, Provider};
    use RollbackCall::*;

    for confirmed in [false, true] {
        expect_rollback(
            &[
                (Journal, State(false)),
                (Detached, Authority(None)),
                (Guard, Authority(None)),
                (ConfirmLocal, State(confirmed)),
            ],
            Ok(confirmed.then_some(Local)),
        )
        .await;
    }
    expect_rollback(
        &[(Journal, State(true)), (Placement, State(false))],
        Ok(None),
    )
    .await;
    expect_rollback(
        &[
            (Journal, State(false)),
            (Detached, Authority(Some("initial-detached"))),
            (Placement, State(true)),
            (Unsent, State(true)),
        ],
        Ok(Some(Local)),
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
                (
                    FenceDetached("current-detached"),
                    Authority(confirmed.then_some("detached-checkpoint")),
                ),
            ],
            Ok(confirmed.then_some(Provider(Some("detached-checkpoint")))),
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
        expect_rollback(&guarded, Ok(None)).await;
    }
    expect_rollback(
        &[
            (Journal, State(false)),
            (Detached, Authority(None)),
            (Guard, Authority(Some("initial-guard"))),
            (Placement, State(true)),
            (Unsent, State(false)),
            (Detached, Authority(Some("now-detached"))),
            (FenceDetached("now-detached"), Authority(None)),
        ],
        Ok(None),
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
        Ok(Some(Provider(None))),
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
    for (provider_reply, expected) in [(Unavailable, Err(FenceProvider)), (State(false), Ok(None))]
    {
        let steps = [prefix.as_slice(), &[(FenceProvider, provider_reply)]].concat();
        expect_rollback(&steps, expected).await;
    }
    let steps = [
        prefix.as_slice(),
        &[(FenceProvider, State(true)), (Placement, State(true))],
    ]
    .concat();
    expect_rollback(&steps, Ok(Some(ProvisionRollbackFinality::Provider(None)))).await;

    for placed in [false, true] {
        let steps = [
            prefix.as_slice(),
            &[
                (FenceProvider, Authority(Some("exact-claim-checkpoint"))),
                (Placement, State(placed)),
            ],
        ]
        .concat();
        expect_rollback(
            &steps,
            Ok(placed.then_some(ProvisionRollbackFinality::Provider(Some(
                "exact-claim-checkpoint",
            )))),
        )
        .await;
    }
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

#[test]
fn provision_boot_keeps_the_original_generation_and_identity() {
    let mut binding = RuntimeBinding {
        boot_id: Some("0123456789abcdef0123456789abcdef".into()),
        provision_generation: Some(7),
        runtime_id: "original-runtime".into(),
        runtime_version: "original-image".into(),
        bound_at: "recorded-binding-time".into(),
    };
    assert_eq!(provision_runtime_boot(None, 7), None);
    assert_eq!(provision_runtime_boot(Some(&binding), 8), None);
    assert_eq!(
        provision_runtime_boot(Some(&binding), 7),
        Some("0123456789abcdef0123456789abcdef")
    );

    binding.boot_id = Some("0123456789Abcdef0123456789abcdef".into());
    assert_eq!(provision_runtime_boot(Some(&binding), 7), None);
    binding.boot_id = None;
    assert_eq!(provision_runtime_boot(Some(&binding), 7), None);
}

#[test]
fn provision_roster_reads_only_pins_and_preserves_returned_grants() {
    use cma_operation_runner::fenced_timeout::provision_sandbox_rules::{
        provision_roster, ProvisionRosterAction as Action,
        ProvisionRosterObservation as Observation,
    };

    assert!(matches!(
        provision_roster::<(), ()>(Observation::Pins(0)),
        Action::Empty
    ));
    assert!(matches!(
        provision_roster::<(), ()>(Observation::Pins(1)),
        Action::ReadCapabilities
    ));
    assert!(matches!(
        provision_roster::<_, ()>(Observation::Capabilities("unsupported", false)),
        Action::Refuse
    ));
    let capabilities = String::from("original grant");
    let address = capabilities.as_ptr();
    let Action::ReadRevisions(capabilities) =
        provision_roster::<_, Vec<u64>>(Observation::Capabilities(capabilities, true))
    else {
        panic!("Conversation must precede the roster read");
    };
    let revisions = vec![33, 77];
    let roster_at = revisions.as_ptr();
    let Action::Ready(capabilities, revisions) =
        provision_roster(Observation::Revisions(capabilities, revisions))
    else {
        panic!("The read roster must be returned");
    };
    assert_eq!(capabilities.as_ptr(), address);
    assert_eq!(revisions.as_ptr(), roster_at);
    assert_eq!(revisions, [33, 77]);
    assert!(matches!(
        provision_roster::<(), ()>(Observation::Unavailable),
        Action::Retry
    ));
    assert!(matches!(
        provision_roster::<(), ()>(Observation::Invalid),
        Action::Refuse
    ));
}

#[test]
fn provision_home_ack_verifies_absence_and_any_changed_coordinate() {
    use cma_operation_runner::fenced_timeout::provision_sandbox_rules::{
        provision_home_ack_requires_verify as requires_verify, ProvisionHomeReceipt,
    };

    let acknowledgement = ProvisionHomeReceipt {
        volume: "original-volume",
        request_digest: "original-digest",
        storage_reference: "original-reference",
        storage_generation: "original-generation",
    };
    assert!(requires_verify(None, acknowledgement, true));
    assert!(!requires_verify(
        Some(acknowledgement),
        acknowledgement,
        true
    ));
    assert!(requires_verify(
        Some(acknowledgement),
        acknowledgement,
        false
    ));
    for changed in [
        ProvisionHomeReceipt {
            volume: "another-volume",
            ..acknowledgement
        },
        ProvisionHomeReceipt {
            request_digest: "another-digest",
            ..acknowledgement
        },
        ProvisionHomeReceipt {
            storage_reference: "another-reference",
            ..acknowledgement
        },
        ProvisionHomeReceipt {
            storage_generation: "another-generation",
            ..acknowledgement
        },
    ] {
        assert!(requires_verify(Some(changed), acknowledgement, true));
    }
}

#[test]
fn provision_bootstrap_receipt_prioritizes_wire_evidence_over_the_snapshot_pin() {
    use cma_operation_runner::fenced_timeout::provision_sandbox_rules::{
        provision_bootstrap_receipt, ProvisionBootstrapPlan, ProvisionBootstrapReadback,
        ProvisionBootstrapRefusal,
    };
    use cma_runtime_wire::wire::v4::{PublishedWorkspace, WorkspacePlan};
    use cma_runtime_wire::{CommandReceipt, WorkspaceSource};

    let workspace = WorkspacePlan {
        workspace_id: "workspace".into(),
        name: "fixture".into(),
        source: WorkspaceSource::RepositorySnapshot {
            url: "https://example.org/fixture".into(),
            reference: Some("A".repeat(40)),
        },
        clone_depth: 2,
        repository_connection_id: None,
    };
    let observed = PublishedWorkspace {
        workspace_id: "workspace".into(),
        name: "fixture".into(),
        path: "/home/cma/fixture".into(),
        resolved_commit: "d".repeat(40),
        source_commit: Some("a".repeat(40)),
    };
    let command = CommandReceipt {
        index: 0,
        exit_code: 0,
        stdout_sha256: "0".repeat(64),
        stderr_sha256: "1".repeat(64),
    };
    let plan = ProvisionBootstrapPlan {
        fence: 7,
        operation: "original-bootstrap",
        workspace: &workspace,
        path: "/home/cma/fixture",
        command_count: 1,
    };
    let readback = ProvisionBootstrapReadback {
        fence: 7,
        operation: "original-bootstrap",
        workspace: &observed,
        commands: std::slice::from_ref(&command),
    };
    assert_eq!(provision_bootstrap_receipt(plan, readback), Ok(()));

    let foreign_commit = PublishedWorkspace {
        source_commit: Some("b".repeat(40)),
        ..observed.clone()
    };
    let wrong_pin = ProvisionBootstrapReadback {
        workspace: &foreign_commit,
        ..readback
    };
    assert_eq!(
        provision_bootstrap_receipt(plan, wrong_pin),
        Err(ProvisionBootstrapRefusal::Startup)
    );
    let bad_last_digest = CommandReceipt {
        stderr_sha256: "A".repeat(64),
        ..command.clone()
    };
    for malformed in [
        ProvisionBootstrapReadback {
            fence: 6,
            ..wrong_pin
        },
        ProvisionBootstrapReadback {
            commands: &[],
            ..wrong_pin
        },
        ProvisionBootstrapReadback {
            commands: std::slice::from_ref(&bad_last_digest),
            ..wrong_pin
        },
    ] {
        assert_eq!(
            provision_bootstrap_receipt(plan, malformed),
            Err(ProvisionBootstrapRefusal::Wire)
        );
    }
}

#[test]
fn provision_bootstrap_request_keeps_home_refusal_and_admitted_execution() {
    use cma_operation_runner::fenced_timeout::provision_sandbox_rules::{
        provision_bootstrap_request_action as next, ProvisionBootstrapRequestAction as Action,
        ProvisionBootstrapRequestObservation as Observation,
    };

    assert!(matches!(
        next::<&str, &str>(Observation::Boot(None)),
        Action::InvalidAuthority
    ));
    assert!(matches!(
        next::<&str, &str>(Observation::Home(
            "original-boot",
            Err("original-home-error")
        )),
        Action::Refuse("original-home-error")
    ));
    for execution in [None, Some((25, 50, 6))] {
        assert!(matches!(
            next::<&str, &str>(Observation::Execution {
                target: "qualified-home",
                boot: "original-boot",
                admitted: execution,
                planned_depth: 7,
            }),
            Action::InvalidAuthority
        ));
    }
    assert!(matches!(
        next::<&str, &str>(Observation::Execution {
            target: "qualified-home",
            boot: "original-boot",
            admitted: Some((25, 50, 6)),
            planned_depth: 6,
        }),
        Action::Build("qualified-home", "original-boot", 25, 50)
    ));
}

#[test]
fn provision_rollback_reads_only_the_original_unresolved_home() {
    use cma_operation_runner::fenced_timeout::provision_sandbox_rules::{
        provision_rollback_home, ProvisionRollbackHome,
    };

    let home = || ProvisionRollbackHome {
        request: ("original-volume", None::<&str>),
        released: false,
        native_claim: false,
        receipt: false,
    };
    assert_eq!(
        provision_rollback_home(false, true, Some(home())),
        Some(("original-volume", None))
    );
    assert_eq!(provision_rollback_home(true, true, Some(home())), None);
    assert_eq!(provision_rollback_home(false, false, Some(home())), None);
    assert_eq!(provision_rollback_home::<()>(false, true, None), None);
    for settled in [
        ProvisionRollbackHome {
            released: true,
            ..home()
        },
        ProvisionRollbackHome {
            native_claim: true,
            ..home()
        },
        ProvisionRollbackHome {
            receipt: true,
            ..home()
        },
    ] {
        assert_eq!(provision_rollback_home(false, true, Some(settled)), None);
    }
}

#[test]
fn provision_progress_preserves_ownership_and_never_regresses_time() {
    use cma_operation_runner::fenced_timeout::provision_sandbox_rules::{
        provision_progress_timestamp, provision_progress_write, ProvisionProgressAction as Action,
        ProvisionProgressWrite as Write,
    };
    for (write, action) in [
        (Write::Applied, Action::Continue),
        (Write::StaleFence, Action::LoseCustody),
        (Write::Superseded, Action::Retry),
        (Write::Unavailable, Action::Retry),
    ] {
        assert_eq!(provision_progress_write(write), action);
    }
    let prior = "2027-01-02T07:00:00.001Z";
    let later = "2027-01-02T07:00:00.002Z";
    assert_eq!(provision_progress_timestamp(prior, later), later);
    assert_eq!(provision_progress_timestamp(later, prior), later);
    assert_eq!(provision_progress_timestamp(prior, prior), prior);
}

#[test]
fn provision_credential_keeps_grant_and_inclusive_expiry_refusals() {
    use cma_operation_runner::fenced_timeout::provision_sandbox_rules::{
        provision_credential as next, ProvisionCredentialAction as Action,
        ProvisionCredentialObservation as Observation,
    };

    assert_eq!(
        next(Observation::Material {
            sandbox: ("original", "another"),
            owner: ("owner", "owner"),
            same_source: true,
            generation: 1,
        }),
        Action::Refuse
    );
    assert_eq!(
        next(Observation::Material {
            sandbox: ("original", "original"),
            owner: ("owner", "owner"),
            same_source: true,
            generation: 1,
        }),
        Action::ValidateSource
    );
    assert_eq!(next(Observation::Source(false)), Action::Refuse);
    assert_eq!(next(Observation::Connection(false, true)), Action::Refuse);
    assert_eq!(next(Observation::Connection(true, false)), Action::Ready);
    assert_eq!(
        next(Observation::Connection(true, true)),
        Action::ReadExpiry
    );
    assert_eq!(next(Observation::Expiry(None, 5)), Action::Refuse);
    assert_eq!(
        next(Observation::Expiry(Some(35), 5)),
        Action::ReadGrant {
            expires: 35,
            now: 5
        }
    );
    let grant = |expires, now, expected| {
        next(Observation::Grant {
            expires,
            now,
            margin: 30,
            actual: "original-grant",
            expected,
        })
    };
    assert_eq!(grant(35, 5, Some("another-grant")), Action::Refuse);
    assert_eq!(grant(35, 5, None), Action::Refuse);
    assert_eq!(grant(35, 5, Some("original-grant")), Action::Expiring);
    assert_eq!(grant(36, 5, Some("original-grant")), Action::Ready);
    assert_eq!(
        grant(u64::MAX, u64::MAX - 1, Some("original-grant")),
        Action::Expiring
    );
}

#[test]
fn provision_home_capture_reads_expiry_only_after_absence() {
    use cma_operation_runner::fenced_timeout::provision_sandbox_rules::{
        provision_home_capture, ProvisionHomeCaptureAction as Action,
        ProvisionHomeCaptureObservation as Observation,
    };

    let next = provision_home_capture::<&str, &str, &str, &str>;
    assert!(matches!(
        next(Observation::Storage(None)),
        Action::MissingStorage
    ));
    assert!(matches!(
        next(Observation::Storage(Some("storage"))),
        Action::CheckScope("storage")
    ));
    assert!(matches!(
        next(Observation::Scope("storage", false)),
        Action::Conflict
    ));
    assert!(matches!(
        next(Observation::Scope("storage", true)),
        Action::ReadInventory("storage")
    ));
    assert!(matches!(
        next(Observation::Inventory(Ok((
            ProvisionHomeReadback::Conflict,
            "rows"
        )))),
        Action::Conflict
    ));
    assert!(matches!(
        next(Observation::Inventory(Ok((
            ProvisionHomeReadback::Missing,
            "rows"
        )))),
        Action::ConfirmExpiry
    ));
    assert!(matches!(
        next(Observation::Inventory(Ok((
            ProvisionHomeReadback::Validate(6),
            "rows"
        )))),
        Action::Validate(6, "rows")
    ));
    assert!(matches!(
        next(Observation::Receipt(Err("bad-receipt"))),
        Action::Refuse("bad-receipt")
    ));
    assert!(matches!(
        next(Observation::Receipt(Ok("receipt"))),
        Action::Observed("receipt")
    ));
    assert!(matches!(
        next(Observation::Expired(Ok(true))),
        Action::Outstanding
    ));
    assert!(matches!(
        next(Observation::Expired(Ok(false))),
        Action::Pending
    ));
    assert!(matches!(
        next(Observation::Expired(Err("mongodb"))),
        Action::Refuse("mongodb")
    ));
}

#[test]
fn provision_pool_replays_after_retry_or_takeover_and_skips_canary() {
    use cma_operation_runner::fenced_timeout::provision_sandbox_rules::{
        provision_warm_pool_entry, ProvisionWarmPoolAction as Action, ProvisionWarmPoolEntry,
    };

    let entry = |pool, canary, attempt, write_fence| ProvisionWarmPoolEntry {
        pool,
        canary,
        attempt,
        write_fence,
        origin_fence: 7,
    };
    assert!(matches!(
        provision_warm_pool_entry(entry(Some("original-pool"), false, 1, 7)),
        Action::Fresh("original-pool")
    ));
    for (attempt, write_fence) in [(2, 7), (1, 8)] {
        assert!(matches!(
            provision_warm_pool_entry(entry(Some("original-pool"), false, attempt, write_fence)),
            Action::ReadOriginal("original-pool")
        ));
    }
    assert!(matches!(
        provision_warm_pool_entry(entry(Some("original-pool"), true, 2, 8)),
        Action::OrdinaryHome
    ));
    assert!(matches!(
        provision_warm_pool_entry(entry(None, false, 2, 8)),
        Action::OrdinaryHome
    ));
}

#[test]
fn provision_pins_execution_without_overwriting_the_original() {
    use cma_operation_runner::fenced_timeout::provision_sandbox_rules::{
        provision_execution_entry, ProvisionExecutionAction as Action,
    };

    for has_home in [true, false] {
        assert!(matches!(
            provision_execution_entry(Some((42, 900)), (43, 800), has_home),
            Action::Keep((42, 900))
        ));
    }
    assert!(matches!(
        provision_execution_entry(None, (43, 800), false),
        Action::Pin((43, 800), false)
    ));
    assert!(matches!(
        provision_execution_entry(None, (43, 800), true),
        Action::Pin((43, 800), true)
    ));
}

#[test]
fn provision_home_preflight_checks_placement_again_before_requesting_grant() {
    use cma_operation_runner::fenced_timeout::provision_sandbox_rules::{
        provision_home_prepare, ProvisionHomePrepareAction as Action,
        ProvisionHomePrepareObservation as Observation,
    };

    let next = provision_home_prepare::<&str, &str, &str, &str>;
    assert!(matches!(
        next(Observation::Home(None)),
        Action::MissingHomeOrStorage
    ));
    assert!(matches!(
        next(Observation::Home(Some("original"))),
        Action::CheckPlacement("original")
    ));
    assert!(matches!(
        next(Observation::BeforePlan("original", Ok(()))),
        Action::ReadStorage("original")
    ));
    assert!(matches!(
        next(Observation::BeforePlan("original", Err("old-fence"))),
        Action::Refuse("old-fence")
    ));
    assert!(matches!(
        next(Observation::Storage("original", Some("storage"))),
        Action::Plan("original", "storage")
    ));
    assert!(matches!(
        next(Observation::Plan(
            "original",
            "storage",
            Err("foreign-home")
        )),
        Action::Refuse("foreign-home")
    ));
    assert!(matches!(
        next(Observation::Plan("original", "storage", Ok("plan"))),
        Action::RecheckPlacement("original", "storage", "plan")
    ));
    assert!(matches!(
        next(Observation::BeforeGrant(
            "original",
            "storage",
            "plan",
            Err("new-fence")
        )),
        Action::Refuse("new-fence")
    ));
    assert!(matches!(
        next(Observation::BeforeGrant(
            "original",
            "storage",
            "plan",
            Ok(())
        )),
        Action::RequestGrant("original", "storage", "plan")
    ));
}

#[test]
fn provision_open_claim_prevents_fallback_to_ordinary_home() {
    use cma_operation_runner::fenced_timeout::provision_sandbox_rules::{
        provision_warm_pool_selection, ProvisionWarmPoolObservation as Observation,
        ProvisionWarmPoolSelection as Selection,
    };

    let next = provision_warm_pool_selection::<&str, &str, &str>;
    assert!(matches!(
        next(Observation::Select(
            Some("retained pool"),
            true,
            Some("release")
        )),
        Selection::Guarded("retained pool")
    ));
    assert!(matches!(
        next(Observation::Select(None, true, Some("release"))),
        Selection::CheckRelease("release")
    ));
    assert!(matches!(
        next(Observation::Select(None, true, None)),
        Selection::Fresh
    ));
    assert!(matches!(
        next(Observation::ReleaseCurrent(true)),
        Selection::Fresh
    ));
    assert!(matches!(
        next(Observation::ReleaseCurrent(false)),
        Selection::RefreshRelease
    ));
    assert!(matches!(
        next(Observation::Adopt(Ok(Some("home")))),
        Selection::Save("home")
    ));
    assert!(matches!(
        next(Observation::Adopt(Ok(None))),
        Selection::ReadOpenClaim
    ));
    assert!(matches!(
        next(Observation::OpenClaim(Ok(true))),
        Selection::Retry
    ));
    assert!(matches!(
        next(Observation::OpenClaim(Ok(false))),
        Selection::OrdinaryHome
    ));
    assert!(matches!(
        next(Observation::OpenClaim(Err("read"))),
        Selection::Refuse("read")
    ));
}

#[test]
fn provision_bootstrap_reads_parent_only_without_a_fresh_binding() {
    use cma_operation_runner::fenced_timeout::provision_sandbox_rules::{
        provision_bootstrap_parent, ProvisionBootstrapParentAction as Action,
        ProvisionBootstrapParentObservation as Observation,
    };
    use MajorOpKind::*;
    use OpExecPhase::*;

    let next = provision_bootstrap_parent::<&str, &str>;
    assert!(matches!(
        next(Observation::Entry(
            ClaimPreparedSandbox,
            Executing,
            Some("foreign")
        )),
        Action::LoseCustody
    ));
    assert!(matches!(
        next(Observation::Entry(ProvisionSandbox, FencingRollback, None)),
        Action::LoseCustody
    ));
    assert!(matches!(
        next(Observation::Entry(
            ProvisionSandbox,
            Executing,
            Some("fresh")
        )),
        Action::ReadRuntime("fresh", true)
    ));
    assert!(matches!(
        next(Observation::Entry(ProvisionSandbox, Executing, None)),
        Action::ReadParent
    ));
    assert!(matches!(
        next(Observation::Read(Ok(Some("reread")))),
        Action::ReadRuntime("reread", false)
    ));
    assert!(matches!(
        next(Observation::Read(Ok(None))),
        Action::LoseCustody
    ));
    assert!(matches!(
        next(Observation::Read(Err("store unavailable"))),
        Action::Refuse("store unavailable")
    ));
    assert!(matches!(
        next(Observation::Runtime("reread", false, false)),
        Action::RuntimeMissing
    ));
    assert!(matches!(
        next(Observation::Runtime("fresh", true, true)),
        Action::Run("fresh", true)
    ));
}

#[test]
fn provision_bootstrap_send_carries_typed_receiver_fault_and_validated_reply() {
    use cma_operation_runner::fenced_timeout::provision_sandbox_rules::{
        provision_bootstrap_send, ProvisionBootstrapSendAction as Action,
        ProvisionBootstrapSendObservation as Observation,
    };
    let next = provision_bootstrap_send::<&str, u64, &str, u32>;
    let binding = RuntimeBinding {
        runtime_id: "original-runtime".into(),
        boot_id: None,
        provision_generation: Some(7),
        runtime_version: "original-image".into(),
        bound_at: "observation".into(),
    };
    assert!(matches!(
        next(Observation::Binding(false, Some(&binding))),
        Action::Adopt
    ));
    assert!(matches!(
        next(Observation::Binding(true, None)),
        Action::BindingMissing
    ));
    assert!(matches!(
        next(Observation::Binding(true, Some(&binding))),
        Action::Fresh(original) if original == &binding
    ));
    assert!(matches!(
        next(Observation::Handle(Ok("retained-runtime"))),
        Action::ConfirmReceiver("retained-runtime")
    ));
    assert!(matches!(
        next(Observation::Reply(Err("store"))),
        Action::ReceiverError("store")
    ));
    assert!(matches!(
        next(Observation::Reply(Ok(None))),
        Action::ReceiverMissing
    ));
    assert!(matches!(
        next(Observation::Reply(Ok(Some(Err(41))))),
        Action::SendRefused(41)
    ));
    assert!(matches!(
        next(Observation::Reply(Ok(Some(Ok(98))))),
        Action::ValidateReceipt(98)
    ));
    assert!(matches!(
        next(Observation::Receipt(98, Err(42))),
        Action::Refuse(42)
    ));
    assert!(matches!(
        next(Observation::Receipt(98, Ok(()))),
        Action::Complete(98)
    ));
}

#[test]
fn provision_keeps_issued_material_or_settles_its_original_error() {
    use cma_operation_runner::fenced_timeout::provision_sandbox_rules::{
        provision_issuance, ProvisionIssuanceAction as Action,
        ProvisionIssuanceObservation as Observation,
    };

    let next = provision_issuance::<&str, u64, &str, u32>;
    assert!(matches!(
        next(Observation::Issuer(None)),
        Action::MissingIssuer
    ));
    assert!(matches!(
        next(Observation::Issuer(Some("original-issuer"))),
        Action::Issue("original-issuer")
    ));
    assert!(matches!(
        next(Observation::Managed(Ok(12))),
        Action::Ready(12)
    ));
    assert!(matches!(
        next(Observation::Managed(Err("uncertain"))),
        Action::Settle("uncertain")
    ));
    assert!(matches!(
        next(Observation::Supplied(Ok(Some(23)))),
        Action::Ready(23)
    ));
    assert!(matches!(
        next(Observation::Supplied(Ok(None))),
        Action::Retry
    ));
    assert!(matches!(
        next(Observation::Supplied(Err(77))),
        Action::Retry
    ));
}

#[test]
fn provision_issuer_refusal_only_honors_confirmed_rollback() {
    use cma_operation_runner::fenced_timeout::provision_sandbox_rules::{
        provision_issuance_refusal, ProvisionIssuanceFailure as Observation,
        ProvisionIssuanceRefusal as Action,
    };
    use cma_operation_runner::fenced_timeout::Confirmed;

    let next = provision_issuance_refusal::<&str, u64, &str>;
    assert!(matches!(
        next(Observation::Issuer("original", true)),
        Action::ReadRuling("original")
    ));
    assert!(matches!(
        next(Observation::Issuer("original", false)),
        Action::Classify("original")
    ));
    for outcome in [Confirmed::Applied(42), Confirmed::Replayed(42)] {
        assert!(matches!(
            next(Observation::Ruling("original", Ok(outcome))),
            Action::Fatal
        ));
    }
    for outcome in [
        Ok(Confirmed::Superseded),
        Ok(Confirmed::StaleFence),
        Err("database"),
    ] {
        assert!(matches!(
            next(Observation::Ruling("original", outcome)),
            Action::Classify("original")
        ));
    }
    assert!(matches!(next(Observation::Classified(true)), Action::Retry));
    assert!(matches!(
        next(Observation::Classified(false)),
        Action::Fatal
    ));
}
#[test]
fn provision_warm_home_recovery_keeps_detached_and_guarded_authority() {
    use cma_operation_runner::fenced_timeout::provision_sandbox_rules::{
        provision_retained_warm_home, ProvisionRetainedWarmHome as Retained,
        ProvisionWarmHomeRecovery as Action,
    };

    let detached = ("original-home-request", "original-home-receipt");
    let pool = String::from("original-guard-pool");
    let unavailable = String::from("original read unavailable");
    assert_eq!(
        provision_retained_warm_home::<_, String, String>(Ok(Some(Retained::Detached(detached)))),
        Ok(Action::SaveDetached(detached))
    );
    assert_eq!(
        provision_retained_warm_home::<(&str, &str), _, String>(Ok(Some(Retained::Guarded(
            pool.clone()
        )))),
        Ok(Action::ReuseGuard(pool))
    );
    assert_eq!(
        provision_retained_warm_home::<(&str, &str), String, String>(Ok(None)),
        Ok(Action::SelectFresh)
    );
    assert_eq!(
        provision_retained_warm_home::<(&str, &str), String, _>(Err(unavailable.clone())),
        Err(unavailable)
    );
}

#[test]
fn provision_home_merge_refuses_older_or_changed_parents() {
    use cma_operation_runner::fenced_timeout::provision_sandbox_rules::{
        provision_home_merge, ProvisionHomeMerge as Observation, ProvisionHomeMergeAction as Action,
    };

    let order = |revision, activity| {
        provision_home_merge::<String>(Observation::Order {
            observed_revision: 2,
            current_revision: revision,
            observed_activity: "2026-01-02T00:00:00Z",
            current_activity: activity,
        })
    };
    assert_eq!(order(1, "2026-01-03T00:00:00Z"), Action::Refuse);
    assert_eq!(order(3, "2026-01-01T00:00:00Z"), Action::Refuse);
    assert_eq!(order(2, "2026-01-02T00:00:00Z"), Action::ComparePreimage);
    assert_eq!(order(3, "2026-01-03T00:00:00Z"), Action::ComparePreimage);
    let unchanged = "exact-current".to_owned();
    assert_eq!(
        provision_home_merge(Observation::Preimage {
            current: unchanged.clone(),
            unchanged: false
        }),
        Action::Refuse
    );
    assert_eq!(
        provision_home_merge(Observation::Preimage {
            current: unchanged.clone(),
            unchanged: true
        }),
        Action::Retain(unchanged)
    );
}

#[test]
fn provision_home_recheck_uses_the_earlier_deadline_with_zero_at_equality() {
    use cma_operation_runner::fenced_timeout::provision_sandbox_rules::{
        provision_home_recheck, ProvisionHomeRecheck as Observation,
        ProvisionHomeRecheckAction as Action,
    };

    let timer = |now_ms, lease, deadline| {
        provision_home_recheck::<u32, String>(Observation::Lease {
            now_ms,
            ends: Some((lease, deadline)),
        })
    };
    assert_eq!(timer(10, 13, 14), Action::SetTimer(Some(3)));
    assert_eq!(timer(10, 14, 13), Action::SetTimer(Some(3)));
    assert_eq!(timer(10, 20, 10), Action::SetTimer(Some(0)));
    assert_eq!(timer(11, 10, 20), Action::SetTimer(None));
    assert_eq!(
        timer(i64::MIN, i64::MAX, i64::MAX),
        Action::SetTimer(Some(i64::MAX as u64))
    );
    let failed = String::from("original Store error");
    assert_eq!(
        provision_home_recheck::<u32, _>(Observation::Parent(10, Err(failed.clone()))),
        Action::RefuseRead(failed)
    );
    assert_eq!(
        provision_home_recheck::<u32, String>(Observation::Parent(10, Ok(Some((37, true, true))))),
        Action::Retry
    );
    assert_eq!(
        provision_home_recheck::<u32, String>(Observation::Parent(10, Ok(None))),
        Action::LoseCustody
    );
}

#[test]
fn provision_release_uses_the_original_image_before_legacy_pin() {
    use cma_operation_runner::fenced_timeout::provision_sandbox_rules::{
        provision_release_selection, ProvisionReleaseAction as Action,
        ProvisionReleaseSelection as Observation,
    };

    let select = |admitted, configured, explicit_image, home_reservation, has_lane_revisions| {
        provision_release_selection(Observation {
            admitted,
            configured,
            configured_version: "configured-image",
            explicit_image,
            home_reservation,
            has_lane_revisions,
        })
    };
    let configured = Some("current-release");
    assert_eq!(
        select(
            Some(("old-release", "old-image", true)),
            configured,
            Some("explicit-image"),
            true,
            true
        ),
        Action::Use(Some("old-release"), "configured-image")
    );
    assert_eq!(
        select(
            Some(("old-release", "old-image", false)),
            configured,
            Some(""),
            false,
            true
        ),
        Action::Use(Some("old-release"), "old-image")
    );
    assert_eq!(
        select(None, configured, Some("explicit-image"), true, true),
        Action::Use(configured, "configured-image")
    );
    assert_eq!(
        select(None, configured, None, true, true),
        Action::CheckCurrent("current-release", "configured-image")
    );
    assert_eq!(
        select(None, None, None, true, false),
        Action::Use(None, "configured-image")
    );
    assert_eq!(
        select(None, configured, None, false, true),
        Action::ReserveLegacy
    );
    assert_eq!(
        select(None, configured, None, false, false),
        Action::Use(configured, "configured-image")
    );
}

#[test]
fn provision_native_home_retry_anchors_only_qualified_pending_claims_at_observation() {
    use cma_operation_runner::fenced_timeout::provision_sandbox_rules::{
        provision_native_home_retry, ProvisionNativeHomeRetry as Observation,
        ProvisionNativeHomeRetryAction as Action,
    };

    let home = |unresolved_native, claim_pending| {
        provision_native_home_retry::<_, _, &str>(Observation::Home {
            failure: "original retry",
            unresolved_native,
            claim_pending,
            configured: std::time::Duration::from_secs(5),
        })
    };
    assert_eq!(home(false, true), Action::Return("original retry"));
    assert_eq!(
        home(true, false),
        Action::FromStart(std::time::Duration::from_secs(5))
    );
    assert_eq!(home(true, true), Action::ReadClass);

    let classify = |class, millis| {
        provision_native_home_retry::<&str, _, _>(Observation::Class {
            class,
            configured: std::time::Duration::from_millis(millis),
            one_second: std::time::Duration::from_secs(1),
            configured_below_cap: millis <= 1000,
        })
    };
    assert_eq!(
        classify(None, 5000),
        Action::FromStart(std::time::Duration::from_secs(5))
    );
    assert_eq!(
        classify(Some("machine"), 5000),
        Action::FromObservation(std::time::Duration::from_secs(1), "machine")
    );
    assert_eq!(
        classify(Some("plain"), 1000),
        Action::FromObservation(std::time::Duration::from_secs(1), "plain")
    );
    assert_eq!(
        classify(Some("plain"), 800),
        Action::FromObservation(std::time::Duration::from_millis(800), "plain")
    );
}
