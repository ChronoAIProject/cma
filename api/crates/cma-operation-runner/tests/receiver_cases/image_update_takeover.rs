use cma_operation_runner::fenced_timeout::{
    Confirmed, OperationContext, OperationResource, QuiescenceTarget,
};
use cma_operation_runner::receiver::{
    image_update_takeover::{
        observe_image_update, prior_launch_evidence, ImageRollbackAnchor, ImageUpdateReceiverPort,
    },
    operation_takeover::{observe_operation, OperationTakeoverPort},
    ImageUpdateLaunchRead,
};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind, OpExecPhase},
    placement::WorkScope,
};
use cma_types::{sandbox_shard_id, SandboxId};
use std::{sync::Mutex, time::Duration};
use tokio::time::Instant;

struct Port {
    calls: Mutex<Vec<&'static str>>,
    dispatch: Option<u64>,
    binding_matches: bool,
    anchor_generation: Option<u64>,
    launch: Confirmed<Option<u64>>,
    sampled_at: Instant,
    cold_target: Option<Option<u64>>,
    held: bool,
    idle: IdleReadback,
}

struct IdleReadback {
    receipt: Option<(Option<&'static str>, &'static str)>,
    parent: bool,
    current_operation: bool,
}

impl Default for IdleReadback {
    fn default() -> Self {
        Self {
            receipt: Some((Some("boot"), "boot")),
            parent: true,
            current_operation: true,
        }
    }
}

#[async_trait::async_trait]
impl OperationTakeoverPort for Port {
    type HeldRow = u64;
    type ReviveDispatch = u64;
    type IdleReceipt = (Option<&'static str>, &'static str);
    type IdleParent = u64;

    fn placement_deadline(&self, _: &WorkScope<'_>, shard: u16) -> Option<Instant> {
        self.record("placement");
        assert_eq!(shard, sandbox_shard_id("sandbox"));
        Some(self.sampled_at + Duration::from_secs(1))
    }

    async fn observe_lease(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<(OperationContext, i64, Option<u64>)>, Self::Error> {
        self.record("lease");
        Ok(Some((ctx.clone(), 100, self.held.then_some(17))))
    }

    async fn confirm_missing_lease(
        &self,
        requested: &OperationContext,
        persisted: &OperationContext,
    ) -> Result<(), Self::Error> {
        self.record("missing lease");
        assert_eq!(persisted, requested);
        Err("phase store refused")
    }

    fn retained_target(&self, _: &OperationContext) -> Option<u64> {
        self.record("retained");
        Some(4)
    }

    fn cold_target(&self, _: &OperationContext, row: &u64) -> Result<Option<Option<u64>>, Self::Error> {
        self.record("cold");
        assert_eq!(*row, 17);
        Ok(self.cold_target)
    }

    fn allocated_target(&self, _: &OperationContext, row: &u64) -> Result<Option<u64>, Self::Error> {
        self.record("allocation");
        assert_eq!(*row, 17);
        Ok(Some(8))
    }

    fn decode_revive_dispatch(&self, _: &OperationContext, row: &u64) -> Result<Option<u64>, Self::Error> {
        self.record("revive dispatch");
        assert_eq!(*row, 17);
        Ok(self.dispatch)
    }

    fn revive_binding_matches(&self, _: &OperationContext, row: &u64, dispatch: &u64) -> Result<bool, Self::Error> {
        self.record("revive binding");
        assert_eq!((*row, *dispatch), (17, 9));
        Ok(self.binding_matches)
    }

    fn revive_target(&self, _: &OperationContext, dispatch: u64) -> Option<u64> {
        self.record("revive target");
        Some(dispatch)
    }

    async fn read_idle_receipt(&self, _: &OperationContext) -> Result<Option<Self::IdleReceipt>, Self::Error> {
        self.record("idle receipt");
        Ok(self.idle.receipt)
    }

    async fn read_idle_parent(&self, _: &OperationContext) -> Result<Option<u64>, Self::Error> {
        self.record("idle parent");
        Ok(self.idle.parent.then_some(6))
    }

    fn idle_target(&self, _: &OperationContext, parent: &u64, _: &Self::IdleReceipt) -> Option<u64> {
        self.record("idle target");
        Some(*parent)
    }

    fn idle_receipt_boots<'a>(&self, receipt: &'a Self::IdleReceipt) -> (Option<&'a str>, &'a str) {
        *receipt
    }

    async fn idle_binding_matches(&self, _: &OperationContext, target: &u64) -> Result<bool, Self::Error> {
        self.record("idle binding");
        assert_eq!(*target, 6);
        Ok(self.binding_matches)
    }

    async fn read_admitted_operation(&self, ctx: &OperationContext, shard: u16) -> Result<Option<OperationContext>, Self::Error> {
        self.record("admitted operation");
        assert_eq!(shard, sandbox_shard_id("sandbox"));
        let mut current = ctx.clone();
        if !self.idle.current_operation {
            current.lease.op_fence += 1;
        }
        Ok(Some(current))
    }
}

impl Port {
    fn record(&self, call: &'static str) {
        self.calls.lock().unwrap().push(call);
    }
}

#[async_trait::async_trait]
impl ImageUpdateReceiverPort for Port {
    type Parent = u64;
    type Dispatch = u64;
    type Target = u64;
    type Permit = u64;
    type Grant = (u64, Instant);
    type Error = &'static str;

    async fn read_target(&self, ctx: &OperationContext) -> Result<Option<u64>, Self::Error> {
        assert_eq!(ctx.sandbox_id.as_str(), "sandbox");
        self.record("target");
        Ok(Some(7))
    }
    async fn read_dispatch(&self, _: &OperationContext) -> Result<Option<u64>, Self::Error> {
        self.record("dispatch");
        Ok(self.dispatch)
    }
    async fn binding_matches(
        &self,
        _: &OperationContext,
        dispatch: &u64,
    ) -> Result<bool, Self::Error> {
        assert_eq!(*dispatch, 9);
        self.record("binding");
        Ok(self.binding_matches)
    }
    fn replacement(&self, _: &OperationContext, parent: &u64, dispatch: u64) -> Option<u64> {
        assert_eq!(*parent, 7);
        self.record("replacement");
        Some(dispatch)
    }
    fn original(&self, _: &OperationContext, parent: &u64) -> Option<u64> {
        self.record("original");
        Some(*parent)
    }
    fn generation(&self, target: &u64) -> u64 {
        *target
    }
    async fn server_time_ms(&self) -> Result<i64, Self::Error> {
        self.record("server time");
        Ok(100)
    }
    async fn read_anchor(
        &self,
        _: &OperationContext,
    ) -> Result<Option<ImageRollbackAnchor>, Self::Error> {
        self.record("anchor");
        Ok(self
            .anchor_generation
            .map(|generation| ImageRollbackAnchor {
                generation,
                deadline_at_ms: 400,
            }))
    }
    async fn original_launch(
        &self,
        _: &OperationContext,
    ) -> Result<Confirmed<Option<u64>>, Self::Error> {
        self.record("executing permit");
        Ok(self.launch)
    }
    async fn rollback_launch(
        &self,
        _: &OperationContext,
    ) -> Result<Confirmed<Option<u64>>, Self::Error> {
        self.record("rollback permit");
        Ok(self.launch)
    }
    fn active_deadline(
        &self,
        scope: &WorkScope<'_>,
        shard: u16,
        started: Instant,
        now: i64,
        deadline: i64,
    ) -> Option<Instant> {
        assert_eq!(scope.placement_revision, 2);
        assert_eq!(shard, sandbox_shard_id("sandbox"));
        assert_eq!((started, now, deadline), (self.sampled_at, 100, 400));
        self.record("deadline");
        Some(started + Duration::from_millis(300))
    }
    fn grant(
        &self,
        scope: &WorkScope<'_>,
        shard: u16,
        target: u64,
        fence: u64,
        until: Instant,
    ) -> Option<Self::Grant> {
        self.record("grant");
        assert_eq!(scope.member_instance_id, "owner");
        assert_eq!(shard, sandbox_shard_id("sandbox"));
        assert_eq!(fence, 1);
        Some((target, until))
    }
}

fn operation(phase: OpExecPhase) -> OperationContext {
    let mut lease = ActiveOpLease::successor(
        None,
        "update".into(),
        MajorOpKind::UpdateSandboxImage,
        "owner".into(),
        0,
    )
    .unwrap();
    lease.phase = phase;
    OperationContext {
        sandbox_id: SandboxId("sandbox".into()),
        resource: OperationResource::Sandbox,
        lease,
        owner_epoch: 4,
        runtime_generation: 9,
        attempt: 1,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: "sandbox".into(),
            claim: None,
            controller: None,
        },
    }
}

#[tokio::test(start_paused = true)]
async fn image_takeover_reads_only_the_effects_for_the_observed_receiver() {
    use Confirmed::{Applied, Replayed, StaleFence};
    use OpExecPhase::{Executing, FencingRollback as Rollback};
    let now = Instant::now();
    let scope = WorkScope {
        member_instance_id: "owner",
        protocol: 1,
        buckets: &[1],
        placement_revision: 2,
    };
    let until = now + Duration::from_secs(1);
    let capped = now + Duration::from_millis(300);
    let scenarios: &[(_, _, _, _, _, &[&str])] = &[
        (
            Executing,
            None,
            None,
            Replayed(None),
            Some((7, until)),
            &[
                "target",
                "dispatch",
                "original",
                "executing permit",
                "grant",
            ],
        ),
        (
            Executing,
            None,
            None,
            Applied(None),
            None,
            &["target", "dispatch", "original", "executing permit"],
        ),
        (
            Rollback,
            None,
            None,
            Replayed(None),
            Some((7, until)),
            &[
                "target",
                "dispatch",
                "original",
                "anchor",
                "rollback permit",
                "grant",
            ],
        ),
        (
            Rollback,
            None,
            Some(9),
            StaleFence,
            None,
            &["target", "dispatch", "original", "anchor"],
        ),
        (
            Executing,
            Some(9),
            None,
            StaleFence,
            Some((9, until)),
            &["target", "dispatch", "binding", "replacement", "grant"],
        ),
        (
            Rollback,
            Some(9),
            Some(8),
            StaleFence,
            None,
            &[
                "target",
                "dispatch",
                "binding",
                "replacement",
                "server time",
                "anchor",
            ],
        ),
        (
            Rollback,
            Some(9),
            Some(9),
            StaleFence,
            Some((9, capped)),
            &[
                "target",
                "dispatch",
                "binding",
                "replacement",
                "server time",
                "anchor",
                "deadline",
                "grant",
            ],
        ),
    ];
    for &(phase, dispatch, anchor_generation, launch, expected, calls) in scenarios {
        let port = Port {
            calls: Mutex::new(Vec::new()),
            dispatch,
            binding_matches: true,
            anchor_generation,
            launch,
            sampled_at: now,
            cold_target: None,
            held: true,
            idle: IdleReadback::default(),
        };
        assert_eq!(
            observe_image_update(&port, &scope, &operation(phase), until).await,
            Ok(expected)
        );
        assert_eq!(port.calls.into_inner().unwrap().as_slice(), calls);
    }

    let port = Port {
        calls: Mutex::new(Vec::new()),
        dispatch: Some(9),
        binding_matches: false,
        anchor_generation: Some(9),
        launch: StaleFence,
        sampled_at: now,
        cold_target: None,
        held: true,
        idle: IdleReadback::default(),
    };
    assert_eq!(
        observe_image_update(&port, &scope, &operation(Rollback), until).await,
        Ok(None),
    );
    assert_eq!(
        port.calls.into_inner().unwrap().as_slice(),
        ["target", "dispatch", "binding"],
    );

    for limit in [now + Duration::from_millis(299), capped] {
        let port = Port {
            calls: Mutex::new(Vec::new()),
            dispatch: Some(9),
            binding_matches: true,
            anchor_generation: Some(9),
            launch: StaleFence,
            sampled_at: now,
            cold_target: None,
            held: true,
            idle: IdleReadback::default(),
        };
        assert_eq!(
            observe_image_update(&port, &scope, &operation(Rollback), limit).await,
            Ok(Some((9, limit))),
        );
    }
}

#[tokio::test(start_paused = true)]
async fn cold_observation_distinguishes_missing_and_refused_parent() {
    let now = Instant::now();
    let until = now + Duration::from_millis(300);
    let port = |cold_target, held| Port {
        calls: Mutex::new(Vec::new()),
        dispatch: Some(9),
        binding_matches: true,
        anchor_generation: None,
        launch: Confirmed::StaleFence,
        sampled_at: now,
        cold_target,
        held,
        idle: IdleReadback::default(),
    };
    let scope = WorkScope {
        member_instance_id: "owner",
        protocol: 1,
        buckets: &[1],
        placement_revision: 2,
    };
    let mut cold = operation(OpExecPhase::Executing);
    cold.lease.op_kind = MajorOpKind::ProvisionSandbox;
    cold.lease.lease_until_ms = 400;
    cold.lease.deadline_at_ms = 400;

    let cases: &[(_, _, &[&str])] = &[
        (None, Some((8, until)), &["placement", "lease", "deadline", "cold", "allocation", "grant"]),
        (Some(None), None, &["placement", "lease", "deadline", "cold"]),
        (Some(Some(7)), Some((7, until)), &["placement", "lease", "deadline", "cold", "grant"]),
    ];
    for &(observation, expected, calls) in cases {
        let port = port(observation, true);
        assert_eq!(observe_operation(&port, &scope, &cold).await, Ok(expected));
        assert_eq!(port.calls.into_inner().unwrap(), calls);
    }

    let missing = port(None, false);
    assert_eq!(observe_operation(&missing, &scope, &cold).await, Err("phase store refused"));
    assert_eq!(missing.calls.into_inner().unwrap(), ["placement", "lease", "missing lease"]);

    let mut revive = cold.clone();
    revive.lease.op_kind = MajorOpKind::ReviveSandbox;
    let dispatched = port(None, true);
    assert_eq!(observe_operation(&dispatched, &scope, &revive).await, Ok(Some((9, until))));
    assert_eq!(dispatched.calls.into_inner().unwrap(), [
        "placement", "lease", "deadline", "revive dispatch", "revive binding", "revive target", "grant",
    ]);

    revive.lease.phase = OpExecPhase::FencingRollback;
    let rollback = port(None, true);
    assert_eq!(observe_operation(&rollback, &scope, &revive).await, Ok(Some((6, until))));
    assert_eq!(rollback.calls.into_inner().unwrap(), [
        "placement", "lease", "deadline", "idle receipt", "idle parent", "idle target",
        "admitted operation", "grant",
    ]);
}

#[tokio::test(start_paused = true)]
async fn idle_reopen_observes_receipt_binding_and_current_attempt_in_order() {
    use cma_operation_runner::receiver::operation_takeover::observe_revive;

    let now = Instant::now();
    let mut ctx = operation(OpExecPhase::FencingRollback);
    ctx.lease.op_kind = MajorOpKind::ReviveSandbox;
    let port = |idle, binding_matches| Port {
        calls: Mutex::new(Vec::new()),
        dispatch: Some(9),
        binding_matches,
        anchor_generation: None,
        launch: Confirmed::StaleFence,
        sampled_at: now,
        cold_target: None,
        held: true,
        idle,
    };
    let cases: &[(_, _, _, &[&str])] = &[
        (IdleReadback { receipt: None, ..Default::default() }, true, None, &["idle receipt"]),
        (IdleReadback { parent: false, ..Default::default() }, true, None, &["idle receipt", "idle parent"]),
        (IdleReadback::default(), false, Some(6), &["idle receipt", "idle parent", "idle target", "admitted operation"]),
        (IdleReadback { receipt: Some((Some("old"), "new")), ..Default::default() }, false, None,
            &["idle receipt", "idle parent", "idle target", "idle binding"]),
        (IdleReadback { receipt: Some((None, "new")), current_operation: false, ..Default::default() }, true, None,
            &["idle receipt", "idle parent", "idle target", "idle binding", "admitted operation"]),
    ];
    for (observed, binding_matches, expected, calls) in cases {
        let port = port(IdleReadback { ..*observed }, *binding_matches);
        assert_eq!(observe_revive(&port, &ctx, &17).await, Ok(*expected));
        assert_eq!(port.calls.into_inner().unwrap().as_slice(), *calls);
    }
}

#[test]
fn image_takeover_preserves_each_launch_disposition() {
    for (launch, expected) in [
        (Confirmed::Applied(None), ImageUpdateLaunchRead::Applied),
        (
            Confirmed::Replayed(None),
            ImageUpdateLaunchRead::Replayed {
                permit_present: false,
            },
        ),
        (
            Confirmed::Replayed(Some(7)),
            ImageUpdateLaunchRead::Replayed {
                permit_present: true,
            },
        ),
        (Confirmed::StaleFence, ImageUpdateLaunchRead::StaleFence),
        (Confirmed::Superseded, ImageUpdateLaunchRead::Superseded),
    ] {
        assert_eq!(prior_launch_evidence(&launch), expected);
    }
}
