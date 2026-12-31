use cma_operation_runner::fenced_timeout::{
    Confirmed, OperationContext, OperationResource, QuiescenceTarget,
};
use cma_operation_runner::receiver::{
    image_update_takeover::{
        observe_image_update, prior_launch_evidence, ImageRollbackAnchor, ImageUpdateReceiverPort,
    },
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
        };
        assert_eq!(
            observe_image_update(&port, &scope, &operation(Rollback), limit).await,
            Ok(Some((9, limit))),
        );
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
