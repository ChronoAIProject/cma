//! Exercise the ordered port and anchor decisions against recorded replies.

use cma_operation_runner::fenced_timeout::{
    image_update_rules::{
        anchor_after_attempt, anchor_budget_ms, anchor_park_source, AnchorNext, AnchorPark,
    },
    Confirmed, PhaseBError,
};
use std::future::{poll_fn, Future};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};

use cma_operation_runner::fenced_timeout::image_update::{
    execute_image_update_target, park_image_anchor, stop_before_anchor, AnchorParkPort,
    ImageUpdateTargetPort, StoppedSource, TargetStopPort,
};
use tokio::sync::Notify;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Effect {
    ReadStart,
    ReadOriginalStop,
    SuspendOriginal,
    ReserveStart,
    Boot(u64),
}

struct Recorder {
    retained: Option<u64>,
    stopped: Option<u64>,
    fail_at: Option<Effect>,
    calls: Mutex<Vec<Effect>>,
    suspend_release: Option<Notify>,
}

impl Recorder {
    async fn run(
        retained: Option<u64>,
        stopped: Option<u64>,
        fail_at: Option<Effect>,
        result: Result<u64, Effect>,
        order: &[Effect],
    ) {
        let adapter = Self {
            retained,
            stopped,
            fail_at,
            calls: Mutex::default(),
            suspend_release: None,
        };
        assert_eq!(execute_image_update_target(&adapter).await, result);
        assert_eq!(adapter.calls.into_inner().unwrap(), order);
    }

    fn record(&self, effect: Effect) -> Result<(), Effect> {
        self.calls.lock().unwrap().push(effect);
        if self.fail_at == Some(effect) {
            Err(effect)
        } else {
            Ok(())
        }
    }
}

impl ImageUpdateTargetPort for Recorder {
    type Permit = u64;
    type StoppedProvider = u64;
    type Boot = u64;
    type Error = Effect;

    async fn read_start_target(&self) -> Result<Option<u64>, Effect> {
        self.record(Effect::ReadStart).map(|()| self.retained)
    }

    fn read_original_stop(&self) -> Result<Option<u64>, Effect> {
        self.record(Effect::ReadOriginalStop).map(|()| self.stopped)
    }

    async fn suspend_original(&self) -> Result<(), Effect> {
        self.record(Effect::SuspendOriginal)?;
        if let Some(release) = &self.suspend_release {
            release.notified().await;
        }
        Ok(())
    }

    async fn reserve_start_target(&self) -> Result<u64, Effect> {
        self.record(Effect::ReserveStart).map(|()| 128)
    }

    async fn boot_target(&self, permit: u64) -> Result<u64, Effect> {
        // This effect consumes the returned permit, including an existing permit on replay.
        self.record(Effect::Boot(permit)).map(|()| permit)
    }
}

#[tokio::test]
async fn boot_uses_the_retained_permit_or_confirms_original_stop() {
    use Effect::*;

    Recorder::run(Some(73), None, None, Ok(73), &[ReadStart, Boot(73)]).await;
    Recorder::run(
        None,
        Some(41),
        None,
        Ok(128),
        &[ReadStart, ReadOriginalStop, ReserveStart, Boot(128)],
    )
    .await;
    Recorder::run(
        None,
        None,
        None,
        Ok(128),
        &[
            ReadStart,
            ReadOriginalStop,
            SuspendOriginal,
            ReserveStart,
            Boot(128),
        ],
    )
    .await;
}

#[tokio::test]
async fn a_failed_effect_preserves_its_error_and_prevents_later_effects() {
    use Effect::*;

    let sequence = [
        ReadStart,
        ReadOriginalStop,
        SuspendOriginal,
        ReserveStart,
        Boot(128),
    ];
    for (index, &error) in sequence.iter().enumerate() {
        Recorder::run(None, None, Some(error), Err(error), &sequence[..=index]).await;
    }
    Recorder::run(
        Some(73),
        None,
        Some(Boot(73)),
        Err(Boot(73)),
        &[ReadStart, Boot(73)],
    )
    .await;
}

#[tokio::test]
async fn an_in_flight_suspend_holds_reservation_and_boot() {
    use Effect::*;

    let release = Notify::new();
    let effects = Recorder {
        retained: None,
        stopped: None,
        fail_at: None,
        calls: Mutex::default(),
        suspend_release: Some(release),
    };
    let mut attempt = std::pin::pin!(execute_image_update_target(&effects));
    poll_fn(|context| {
        assert!(attempt.as_mut().poll(context).is_pending());
        Poll::Ready(())
    })
    .await;
    assert_eq!(
        *effects.calls.lock().unwrap(),
        [ReadStart, ReadOriginalStop, SuspendOriginal]
    );
    effects.suspend_release.as_ref().unwrap().notify_one();

    assert_eq!(attempt.await, Ok(128));
    assert_eq!(
        *effects.calls.lock().unwrap(),
        [
            ReadStart,
            ReadOriginalStop,
            SuspendOriginal,
            ReserveStart,
            Boot(128)
        ]
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RollbackEffect {
    CloseTargetLaunch,
    VerifyOriginalStop,
    StopTarget,
    StopOriginal,
}

struct RollbackRecorder {
    closed: Option<u64>,
    already_stopped: bool,
    failure: Option<RollbackEffect>,
    calls: Mutex<Vec<RollbackEffect>>,
    launch_closed: AtomicBool,
}

impl RollbackRecorder {
    fn record(&self, effect: RollbackEffect) -> Result<(), RollbackEffect> {
        self.calls.lock().unwrap().push(effect);
        if self.failure == Some(effect) {
            Err(effect)
        } else {
            Ok(())
        }
    }
}

impl TargetStopPort for RollbackRecorder {
    type Permit = u64;
    type ObservationError = RollbackEffect;
    type Error = RollbackEffect;

    async fn close_target_launch(&self) -> Result<Option<u64>, RollbackEffect> {
        self.record(RollbackEffect::CloseTargetLaunch)?;
        poll_fn(|_| {
            if self.launch_closed.load(Ordering::Acquire) {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await;
        Ok(self.closed)
    }

    async fn verify_original_stopped(&self) -> Result<(), RollbackEffect> {
        self.record(RollbackEffect::VerifyOriginalStop)?;
        self.already_stopped
            .then_some(())
            .ok_or(RollbackEffect::VerifyOriginalStop)
    }

    async fn stop_target(&self) -> Result<(), RollbackEffect> {
        self.record(RollbackEffect::StopTarget)
    }

    async fn stop_original(&self) -> Result<(), RollbackEffect> {
        self.record(RollbackEffect::StopOriginal)
    }
}

fn run(
    closed: Option<u64>,
    stopped: bool,
    failure: Option<RollbackEffect>,
    expected: Result<StoppedSource<u64>, RollbackEffect>,
    effects: &[RollbackEffect],
) {
    let port = RollbackRecorder {
        closed,
        already_stopped: stopped,
        failure,
        calls: Mutex::default(),
        launch_closed: AtomicBool::new(true),
    };
    {
        let mut future = std::pin::pin!(stop_before_anchor(&port));
        let mut context = Context::from_waker(Waker::noop());
        assert_eq!(future.as_mut().poll(&mut context), Poll::Ready(expected));
    }
    assert_eq!(port.calls.into_inner().unwrap(), effects);
}

#[test]
fn target_finality_follows_the_launch_closure_and_source_stop() {
    use RollbackEffect::*;

    for closed_launch in [None, Some(73)] {
        run(
            closed_launch,
            true,
            None,
            Ok(StoppedSource::Original { closed_launch }),
            &[CloseTargetLaunch, VerifyOriginalStop],
        );
    }
    run(
        Some(73),
        false,
        None,
        Ok(StoppedSource::Target { closed_launch: 73 }),
        &[CloseTargetLaunch, VerifyOriginalStop, StopTarget],
    );
    run(
        None,
        false,
        None,
        Ok(StoppedSource::Original {
            closed_launch: None,
        }),
        &[CloseTargetLaunch, VerifyOriginalStop, StopOriginal],
    );
    run(
        Some(73),
        true,
        Some(CloseTargetLaunch),
        Err(CloseTargetLaunch),
        &[CloseTargetLaunch],
    );
    run(
        Some(73),
        false,
        Some(StopTarget),
        Err(StopTarget),
        &[CloseTargetLaunch, VerifyOriginalStop, StopTarget],
    );
    run(
        None,
        false,
        Some(StopOriginal),
        Err(StopOriginal),
        &[CloseTargetLaunch, VerifyOriginalStop, StopOriginal],
    );
}

#[test]
fn pending_launch_close_prevents_original_probe_and_target_stop() {
    use RollbackEffect::*;

    let port = RollbackRecorder {
        closed: Some(73),
        already_stopped: false,
        failure: None,
        calls: Mutex::default(),
        launch_closed: AtomicBool::new(false),
    };
    let mut future = std::pin::pin!(stop_before_anchor(&port));
    let mut context = Context::from_waker(Waker::noop());
    assert!(future.as_mut().poll(&mut context).is_pending());
    assert_eq!(*port.calls.lock().unwrap(), [CloseTargetLaunch]);

    port.launch_closed.store(true, Ordering::Release);
    assert_eq!(
        future.as_mut().poll(&mut context),
        Poll::Ready(Ok(StoppedSource::Target { closed_launch: 73 }))
    );
    assert_eq!(
        *port.calls.lock().unwrap(),
        [CloseTargetLaunch, VerifyOriginalStop, StopTarget]
    );
}

#[test]
fn anchor_budget_matches_the_existing_signed_subtraction() {
    let times = [i64::MIN, i64::MIN + 1, -1, 0, 1, i64::MAX - 1, i64::MAX];
    for deadline in times {
        for now in times {
            let expected = deadline
                .checked_sub(now)
                .filter(|interval| *interval > 0)
                .map(|interval| u64::try_from(interval).unwrap());
            assert_eq!(anchor_budget_ms(deadline, now), expected);
        }
    }
}

#[test]
fn custody_loss_and_unverified_runtime_skip_the_clock() {
    use PhaseBError::*;

    for failure in [
        RetryAfter(13),
        RetryNativeHomeAt {
            ready_at: 17,
            class: Some("wait"),
        },
        Fatal,
        CreateCredentialExpiry,
    ] {
        assert_eq!(
            anchor_after_attempt::<u32, u32, u32>(Some(Err(failure))),
            AnchorNext::ReadServerTime
        );
    }
    assert_eq!(
        anchor_after_attempt::<u32, u32, u32>(None),
        AnchorNext::ReadServerTime
    );
    assert_eq!(
        anchor_after_attempt::<u32, u32, u32>(Some(Err(CustodyLost))),
        AnchorNext::Yield
    );
    assert_eq!(
        anchor_after_attempt::<u32, u32, u32>(Some(Err(RetainedRuntimeUnverified))),
        AnchorNext::RetainedRuntimeUnverified,
    );
    assert_eq!(
        anchor_after_attempt::<u32, u32, u32>(Some(Ok(41))),
        AnchorNext::PublishReopen(41)
    );
}

#[test]
fn closed_anchor_launch_never_authorizes_a_stale_writer() {
    use PhaseBError::*;

    let next = |observed, original, generation, closed| {
        anchor_park_source::<u64, u64, u64>(observed, original, generation, closed)
    };
    assert_eq!(
        next(Err(CustodyLost), Some(2), 2, Some(47)),
        AnchorPark::Refuse(CustodyLost),
    );
    assert_eq!(
        next(Err(RetryAfter(19)), Some(2), 2, None),
        AnchorPark::Refuse(RetryAfter(19)),
    );
    assert_eq!(
        next(Err(Fatal), Some(2), 2, Some(47)),
        AnchorPark::SuspendAnchor,
    );
    assert_eq!(next(Ok(()), Some(2), 2, None), AnchorPark::KeepOriginal);
    assert_eq!(next(Ok(()), Some(2), 3, None), AnchorPark::ParkSource);
    assert_eq!(next(Ok(()), None, 2, None), AnchorPark::ParkSource);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ParkEffect {
    Inspect,
    ReadReservation,
    CheckPlacement,
    Park(u64),
    VerifyStopped,
}

struct ParkRecorder {
    retained: bool,
    failure: Option<ParkEffect>,
    read_ready: AtomicBool,
    calls: Mutex<Vec<ParkEffect>>,
}

impl ParkRecorder {
    fn new(retained: bool, failure: Option<ParkEffect>, read_ready: bool) -> Self {
        Self {
            retained,
            failure,
            read_ready: AtomicBool::new(read_ready),
            calls: Mutex::default(),
        }
    }

    fn record(&self, effect: ParkEffect) -> Result<(), ParkEffect> {
        self.calls.lock().unwrap().push(effect);
        if self.failure == Some(effect) {
            Err(effect)
        } else {
            Ok(())
        }
    }
}

impl AnchorParkPort for ParkRecorder {
    type Predecessor = u64;
    type Error = ParkEffect;

    async fn inspect_source(&self) -> Result<u64, ParkEffect> {
        self.record(ParkEffect::Inspect)?;
        Ok(17)
    }

    async fn reservation_retained(&self) -> Result<bool, ParkEffect> {
        self.record(ParkEffect::ReadReservation)?;
        poll_fn(|_| {
            if self.read_ready.load(Ordering::Acquire) {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await;
        Ok(self.retained)
    }

    fn require_placement(&self) -> Result<(), ParkEffect> {
        self.record(ParkEffect::CheckPlacement)
    }

    async fn park_source(&self, predecessor: u64) -> Result<(), ParkEffect> {
        self.record(ParkEffect::Park(predecessor))
    }

    async fn verify_anchor_stopped(&self) -> Result<(), ParkEffect> {
        self.record(ParkEffect::VerifyStopped)
    }
}

fn run_park(
    retained: bool,
    failure: Option<ParkEffect>,
    expected: Result<bool, ParkEffect>,
    calls: &[ParkEffect],
) {
    let port = ParkRecorder::new(retained, failure, true);
    {
        let mut future = std::pin::pin!(park_image_anchor(&port));
        let mut context = Context::from_waker(Waker::noop());
        assert_eq!(future.as_mut().poll(&mut context), Poll::Ready(expected));
    }
    assert_eq!(port.calls.into_inner().unwrap(), calls);
}

#[test]
fn park_rechecks_reservation_before_mutating_the_provider() {
    use ParkEffect::*;

    let order = [
        Inspect,
        ReadReservation,
        CheckPlacement,
        Park(17),
        VerifyStopped,
    ];
    run_park(true, None, Ok(true), &order);
    run_park(false, None, Ok(false), &[Inspect, ReadReservation]);
    for (index, &effect) in order.iter().enumerate() {
        run_park(true, Some(effect), Err(effect), &order[..=index]);
    }
}

#[test]
fn pending_reservation_never_reaches_provider_mutation() {
    use ParkEffect::*;

    let port = ParkRecorder::new(true, None, false);
    let mut future = std::pin::pin!(park_image_anchor(&port));
    let mut context = Context::from_waker(Waker::noop());

    assert!(future.as_mut().poll(&mut context).is_pending());
    assert_eq!(*port.calls.lock().unwrap(), [Inspect, ReadReservation]);
    port.read_ready.store(true, Ordering::Release);
    assert_eq!(future.as_mut().poll(&mut context), Poll::Ready(Ok(true)));
    assert_eq!(
        *port.calls.lock().unwrap(),
        [
            Inspect,
            ReadReservation,
            CheckPlacement,
            Park(17),
            VerifyStopped
        ],
    );
}

use cma_operation_runner::fenced_timeout::image_update_rules::{
    anchor_deadline_ms, image_finality, image_leg, ImageIdentity, ImageLeg,
};
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};

#[test]
fn anchor_reserves_cleanup_time_even_after_the_boot_window() {
    assert_eq!(anchor_deadline_ms(1_000_000, 1_120_000), Some(1_060_000));
    assert_eq!(anchor_deadline_ms(1_045_000, 1_120_000), Some(1_105_000));
    assert_eq!(anchor_deadline_ms(1_115_000, 1_120_000), Some(1_105_000));
    assert_eq!(anchor_deadline_ms(1, 1), Some(1));
    assert_eq!(anchor_deadline_ms(1, 0), None);
    assert_eq!(anchor_deadline_ms(0, 1), None);
    assert_eq!(
        anchor_deadline_ms(i64::MAX - 60_000, i64::MAX),
        Some(i64::MAX - 15_000)
    );
    assert_eq!(anchor_deadline_ms(i64::MAX - 59_999, i64::MAX), None);
}

#[test]
fn only_an_image_update_owns_the_two_legs() {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_reopen_receipt;
    assert!(image_reopen_receipt(Some(ImageLeg::Target), false));
    assert!(image_reopen_receipt(Some(ImageLeg::Anchor), true));
    assert!(!image_reopen_receipt(Some(ImageLeg::Target), true));
    assert!(!image_reopen_receipt(Some(ImageLeg::Anchor), false));
    assert!(!image_reopen_receipt(None, false));
    assert!(!image_reopen_receipt(None, true));
    use MajorOpKind::{ReviveSandbox, UpdateSandboxImage};
    use OpExecPhase::{Executing, FencingRollback};
    assert!(matches!(
        image_leg(UpdateSandboxImage, Executing),
        Some(ImageLeg::Target)
    ));
    assert!(matches!(
        image_leg(UpdateSandboxImage, FencingRollback),
        Some(ImageLeg::Anchor)
    ));
    assert!(image_leg(ReviveSandbox, Executing).is_none());
    assert!(image_leg(ReviveSandbox, FencingRollback).is_none());
}

#[test]
fn unpublished_recovery_needs_the_exact_allocation_and_home() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        image_quiescence_required, image_recovery_claim, image_recovery_fence,
        image_recovery_source, ImageRecoveryClaim, ImageRecoveryRead, ImageRecoverySource,
        ImageRecoveryStep,
    };
    use cma_operation_runner::receiver::ReceiverQuiescence;
    assert!(!image_quiescence_required(None));
    assert!(image_quiescence_required(Some(false)));
    assert!(!image_quiescence_required(Some(true)));
    let kind = MajorOpKind::UpdateSandboxImage;
    let allocation = ReceiverQuiescence::Allocation {
        id: "sandbox",
        claim: Some(("uid", "v1")),
        controller: None,
    };
    assert_eq!(
        image_recovery_claim(kind, "sandbox", allocation),
        Some(("uid", "v1"))
    );
    assert_eq!(image_recovery_claim(kind, "foreign", allocation), None);
    assert_eq!(
        image_recovery_claim(MajorOpKind::ReviveSandbox, "sandbox", allocation),
        None
    );
    for (claim, controller) in [
        (None, None),
        (Some(("uid", "v1")), Some(("controller", "v2"))),
    ] {
        assert_eq!(
            image_recovery_claim(
                kind,
                "sandbox",
                ReceiverQuiescence::Allocation {
                    id: "sandbox",
                    claim,
                    controller,
                }
            ),
            None
        );
    }
    let retained = ImageRecoveryClaim {
        uid: "uid",
        name: "claim",
        sandbox_name: Some("sandbox"),
    };
    let source = ImageRecoverySource {
        operation: "op",
        validated: true,
        running: false,
        original: true,
        retained,
        version: "v1",
        receipt: retained,
        same_request: true,
        home: "home",
    };
    let check = |source, read| image_recovery_source("op", ("uid", "v1"), source, read);
    assert!(matches!(
        check(source, ImageRecoveryRead::Pending),
        ImageRecoveryStep::ReadHome
    ));
    assert!(matches!(
        check(source, ImageRecoveryRead::Observed(Some("home"))),
        ImageRecoveryStep::Admit
    ));
    for home in [None, Some("different")] {
        assert!(matches!(
            check(source, ImageRecoveryRead::Observed(home)),
            ImageRecoveryStep::Refuse
        ));
    }
    for changed in [
        ImageRecoverySource {
            operation: "other",
            ..source
        },
        ImageRecoverySource {
            validated: false,
            ..source
        },
        ImageRecoverySource {
            running: true,
            ..source
        },
        ImageRecoverySource {
            original: false,
            ..source
        },
        ImageRecoverySource {
            version: "v2",
            ..source
        },
        ImageRecoverySource {
            same_request: false,
            ..source
        },
        ImageRecoverySource {
            receipt: ImageRecoveryClaim {
                uid: "other",
                ..retained
            },
            ..source
        },
        ImageRecoverySource {
            receipt: ImageRecoveryClaim {
                name: "other",
                ..retained
            },
            ..source
        },
        ImageRecoverySource {
            receipt: ImageRecoveryClaim {
                sandbox_name: None,
                ..retained
            },
            ..source
        },
    ] {
        assert!(matches!(
            check(changed, ImageRecoveryRead::Pending),
            ImageRecoveryStep::Refuse
        ));
    }
    let phase = OpExecPhase::Executing;
    assert!(image_recovery_fence(kind, phase, "sb", "sb", 7, Some(7)));
    assert!(!image_recovery_fence(
        kind,
        phase,
        "sb",
        "other",
        7,
        Some(7)
    ));
    assert!(!image_recovery_fence(kind, phase, "sb", "sb", 7, Some(8)));
    assert!(!image_recovery_fence(kind, phase, "sb", "sb", 7, None));
    assert!(!image_recovery_fence(
        kind,
        OpExecPhase::FencingRollback,
        "sb",
        "sb",
        7,
        Some(7)
    ));
}

#[test]
fn rollback_preserves_receipt_and_distinguishes_unverified_runtime() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        image_recovery_outcome, ImageRecoveryError,
    };
    let recover = |seen| image_recovery_outcome::<u64, u64, u64>(seen);
    assert!(matches!(recover(Ok(Some(17))), Ok(Some(17))));
    assert!(matches!(recover(Ok(None)), Ok(None)));
    for error in [
        PhaseBError::CustodyLost,
        PhaseBError::RetryAfter(7),
        PhaseBError::RetryNativeHomeAt {
            ready_at: 31,
            class: None,
        },
    ] {
        assert!(matches!(recover(Err(error)), Ok(None)));
    }
    assert!(matches!(
        recover(Err(PhaseBError::RetainedRuntimeUnverified)),
        Err(ImageRecoveryError::Unverified)
    ));
    for error in [PhaseBError::Fatal, PhaseBError::CreateCredentialExpiry] {
        assert!(matches!(
            recover(Err(error)),
            Err(ImageRecoveryError::FinalityRequired)
        ));
    }
}

#[test]
fn rollback_finality_requires_the_original_or_a_closed_target() {
    let admitted = || ImageIdentity {
        operation: "update-1",
        origin: 7,
        runtime: "runtime-1",
        target_generation: 9,
    };
    let closed = Some(&41);
    assert!(image_finality(admitted(), admitted(), 8, 8, None::<&u64>));
    assert!(image_finality(admitted(), admitted(), 8, 9, closed));
    assert!(!image_finality(admitted(), admitted(), 8, 9, None::<&u64>));
    assert!(!image_finality(admitted(), admitted(), 8, 10, closed));
    for changed in [
        ImageIdentity {
            operation: "update-2",
            ..admitted()
        },
        ImageIdentity {
            origin: 8,
            ..admitted()
        },
        ImageIdentity {
            runtime: "runtime-2",
            ..admitted()
        },
        ImageIdentity {
            target_generation: 10,
            ..admitted()
        },
    ] {
        assert!(!image_finality(admitted(), changed, 8, 9, closed));
    }
}

#[test]
fn only_forward_activation_adds_rotated() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        image_update_event, ImageUpdateEvent,
    };
    use cma_sandbox_domain::status::SandboxStatus::{Active, Paused, Rotating};
    assert!(matches!(
        image_update_event(Rotating, Active, false, Some("target")),
        ImageUpdateEvent::Rotated("target")
    ));
    assert!(matches!(
        image_update_event(Rotating, Active, true, Some("original")),
        ImageUpdateEvent::StatusOnly
    ));
    assert!(matches!(
        image_update_event(Rotating, Paused, true, None),
        ImageUpdateEvent::StatusOnly
    ));
    assert!(matches!(
        image_update_event(Rotating, Active, false, None),
        ImageUpdateEvent::MissingImage
    ));
    assert!(matches!(
        image_update_event(Rotating, Active, false, Some("")),
        ImageUpdateEvent::MissingImage
    ));
}

use cma_operation_runner::fenced_timeout::image_update_rules::{
    permit_generation, permit_source, refresh_guard, reuse_permit, ImagePermitKind, LaterEffects,
    PermitAnchorGenerations, PermitSource, RefreshGuard,
};

#[test]
fn six_slots_select_the_admitted_source() {
    use ImagePermitKind::*;
    for role in [SuspendOriginal, SuspendRollbackSource, StartTarget] {
        assert!(matches!(permit_source(role), PermitSource::Original));
    }
    assert!(matches!(permit_source(SuspendTarget), PermitSource::Target));
    assert!(matches!(
        permit_source(StartAnchor),
        PermitSource::Suspended
    ));
    assert!(matches!(permit_source(SuspendAnchor), PermitSource::Anchor));
    let leg = Some(PermitAnchorGenerations {
        suspended_generation: 7,
        generation: 9,
    });
    for (role, expected) in [
        (SuspendOriginal, 6),
        (SuspendRollbackSource, 6),
        (StartTarget, 6),
        (SuspendTarget, 8),
        (StartAnchor, 7),
        (SuspendAnchor, 9),
    ] {
        assert_eq!(
            permit_generation(permit_source(role), Ok(6), 8, leg, 41),
            Ok(expected)
        );
    }
    for role in [StartAnchor, SuspendAnchor] {
        assert_eq!(
            permit_generation(permit_source(role), Ok(6), 8, None, 41),
            Err(41)
        );
    }
    assert_eq!(
        permit_generation(permit_source(StartTarget), Err(43), 8, leg, 41),
        Err(43)
    );
}

#[test]
fn only_unconsumed_suspend_slots_can_refresh() {
    use ImagePermitKind::*;
    for target_launch in [true, false] {
        for rollback in [true, false] {
            for anchor_launch in [true, false] {
                let later = || LaterEffects {
                    target_launch,
                    rollback,
                    anchor_launch,
                };
                assert_eq!(
                    matches!(
                        refresh_guard(SuspendTarget, true, None, later()),
                        Some(RefreshGuard::BeforeRollback)
                    ),
                    !rollback && !anchor_launch,
                );
                for source in [SuspendOriginal, SuspendRollbackSource] {
                    assert_eq!(
                        matches!(
                            refresh_guard(source, false, Some((false, true)), later()),
                            Some(RefreshGuard::BeforeLaunch)
                        ),
                        !target_launch && !anchor_launch,
                    );
                    assert!(refresh_guard(source, true, Some((false, true)), later()).is_none());
                    assert!(refresh_guard(source, false, Some((false, false)), later()).is_none());
                    assert!(refresh_guard(source, false, Some((true, true)), later()).is_none());
                    assert!(refresh_guard(source, false, None, later()).is_none());
                }
                for closed in [StartTarget, StartAnchor, SuspendAnchor] {
                    assert!(refresh_guard(closed, false, Some((false, true)), later()).is_none());
                }
            }
        }
    }
}

#[test]
fn only_target_suspension_reobserves_an_existing_pin() {
    use ImagePermitKind::*;
    for role in [
        SuspendOriginal,
        SuspendRollbackSource,
        StartTarget,
        StartAnchor,
        SuspendAnchor,
    ] {
        assert_eq!(reuse_permit(role, Some(41)), Ok(41));
        assert_eq!(reuse_permit::<u64>(role, None), Err(None));
    }
    assert_eq!(reuse_permit(SuspendTarget, Some(41)), Err(Some(41)));
    assert_eq!(reuse_permit::<u64>(SuspendTarget, None), Err(None));
}

use cma_operation_runner::fenced_timeout::image_update_rules::{
    confirmed_image_permit, original_suspend, prepared_image_permit, unpublished_suspend,
    OriginalSuspend, PreparedImagePermit, UnpublishedSuspend,
};
use cma_operation_runner::fenced_timeout::image_update_rules::{
    exact_permit, launch_source, permit_transition, LaunchSource, PermitPin, TransitionBinding,
    TransitionPin,
};
use cma_operation_runner::fenced_timeout::image_update_rules::{
    original_provider_generation, validate_image_permit, OriginalProvider, PermitAuthority,
    PermitValidation,
};
use cma_operation_runner::fenced_timeout::image_update_rules::{
    prepared_predecessor, stopped_home, stopped_provider, unpublished_source, StoppedProvider,
    UnpublishedSource,
};
use cma_sandbox_contract::runtime::RuntimeTransitionAction::{Resume, Suspend};

fn transition() -> TransitionPin<'static> {
    TransitionPin {
        operation: "op",
        runtime: "rt",
        generation: 7,
        action: Resume,
        uid: "uid",
        version: "1",
    }
}

fn predecessor() -> LaunchSource<'static> {
    LaunchSource {
        uid: "uid",
        version: "1",
        generation: 7,
        home: "home",
        image: "new",
        request: "request",
        journal_recovery: false,
    }
}

#[test]
fn image_effect_failure_distinguishes_custody_refusal_and_retry() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        image_effect_failure, ImageEffectDecision, ImageEffectFailure,
    };
    for unpublished in [false, true] {
        for failure in [
            ImageEffectFailure::StaleFence,
            ImageEffectFailure::Conflict,
            ImageEffectFailure::NotFound,
        ] {
            assert!(matches!(
                image_effect_failure(failure, unpublished),
                ImageEffectDecision::CustodyLost
            ));
        }
        assert!(matches!(
            image_effect_failure(ImageEffectFailure::Unavailable, unpublished),
            ImageEffectDecision::RetryAfterSeconds(1)
        ));
    }
    assert!(matches!(
        image_effect_failure(ImageEffectFailure::Refused, false),
        ImageEffectDecision::Fatal
    ));
    assert!(matches!(
        image_effect_failure(ImageEffectFailure::Refused, true),
        ImageEffectDecision::RetryAfterSeconds(1)
    ));
}

#[test]
fn confirmed_permit_keeps_absence_distinct_from_stale_custody() {
    use cma_operation_runner::fenced_timeout::image_update_rules::confirmed_image_write;
    assert_eq!(
        confirmed_image_write(Confirmed::Applied(Some(17))),
        Some(17)
    );
    assert_eq!(
        confirmed_image_write(Confirmed::Replayed(Some(19))),
        Some(19)
    );
    for observed in [
        Confirmed::Applied(None::<u64>),
        Confirmed::Replayed(None),
        Confirmed::Superseded,
        Confirmed::StaleFence,
    ] {
        assert_eq!(confirmed_image_write(observed), None);
    }
    assert_eq!(
        confirmed_image_permit(Confirmed::Applied(Some(17))),
        Ok(Some(17))
    );
    assert_eq!(
        confirmed_image_permit(Confirmed::Replayed(Some(19))),
        Ok(Some(19))
    );
    assert_eq!(
        confirmed_image_permit(Confirmed::Replayed(None::<u64>)),
        Ok(None)
    );
    assert_eq!(
        confirmed_image_permit::<u64>(Confirmed::StaleFence),
        Err(())
    );
    assert_eq!(
        confirmed_image_permit::<u64>(Confirmed::Superseded),
        Err(())
    );
}

#[test]
fn only_provider_drift_can_reuse_the_prior_suspend() {
    assert!(matches!(
        prepared_image_permit(Some(17), Err::<u64, _>(41), true),
        Ok(PreparedImagePermit::Retain(17))
    ));
    assert!(matches!(
        prepared_image_permit(None::<u64>, Err::<u64, _>(41), true),
        Err(41)
    ));
    assert!(matches!(
        prepared_image_permit(Some(17), Err::<u64, _>(41), false),
        Err(41)
    ));
    assert!(matches!(
        prepared_image_permit(Some(17), Ok::<_, u64>(19), true),
        Ok(PreparedImagePermit::Prepare {
            transition: 19,
            prior: Some(17)
        })
    ));
}

#[test]
fn unpublished_sources_prove_stop_before_provider_mutation() {
    assert!(matches!(
        original_suspend(None::<(u64, bool)>, false),
        OriginalSuspend::Ordinary
    ));
    assert!(matches!(
        original_suspend(Some((17, true)), true),
        OriginalSuspend::Ordinary
    ));
    assert!(matches!(
        original_suspend(Some((17, true)), false),
        OriginalSuspend::Retry
    ));
    assert!(matches!(
        original_suspend(Some((17, false)), false),
        OriginalSuspend::Retry
    ));
    assert!(matches!(
        original_suspend(Some((17, false)), true),
        OriginalSuspend::Inspect(17)
    ));
    assert!(matches!(
        unpublished_suspend(Some(17), true),
        UnpublishedSuspend::Stopped
    ));
    assert!(matches!(
        unpublished_suspend(Some(17), false),
        UnpublishedSuspend::Refresh(17)
    ));
    assert!(matches!(
        unpublished_suspend(None::<u64>, true),
        UnpublishedSuspend::Reserve
    ));
}

#[test]
fn resume_inspects_the_source_and_refresh_requires_a_prior() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        image_permit_request, inspect_image_predecessor, ImagePermitRequest,
    };
    assert!(inspect_image_predecessor(Resume));
    assert!(!inspect_image_predecessor(Suspend));
    assert!(matches!(
        image_permit_request(None, 19),
        ImagePermitRequest::Reserve(19)
    ));
    assert!(matches!(
        image_permit_request(Some(17), 19),
        ImagePermitRequest::Refresh {
            prior: 17,
            proposed: 19
        }
    ));
}

#[test]
fn scoped_predecessor_must_match_the_adopted_source() {
    let provider = || StoppedProvider {
        source: 17,
        generation: 7,
        image: "old",
        home: "home",
    };
    let eligible = stopped_provider(7, Some("old"), Some(provider())).unwrap();
    assert_eq!(eligible, (17, "home"));
    for (generation, image) in [(8, Some("old")), (7, None), (7, Some("new"))] {
        assert_eq!(stopped_provider(generation, image, Some(provider())), None);
    }
    assert_eq!(stopped_home(eligible, Some("home")), Some(17));
    assert_eq!(stopped_home(eligible, Some("another-home")), None);
    assert_eq!(stopped_home(eligible, None), None);
    assert!(prepared_predecessor("uid", "1", "uid", "1"));
    assert!(!prepared_predecessor("uid", "1", "other", "1"));
    assert!(!prepared_predecessor("uid", "1", "uid", "2"));
}

#[test]
fn unpublished_source_must_survive_the_second_read() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        unpublished_continuation, UnpublishedPermit, UnpublishedStep,
    };
    let source = UnpublishedSource {
        recovery: true,
        home: true,
        suspended: true,
        running: false,
    };
    assert!(unpublished_source(Some(source)));
    assert!(!unpublished_source(None));
    let held = PermitPin {
        transition: TransitionPin {
            action: Suspend,
            ..transition()
        },
        predecessor: None,
    };
    let changed = PermitPin {
        transition: TransitionPin {
            version: "2",
            ..held.transition
        },
        predecessor: None,
    };
    assert!(matches!(
        unpublished_continuation(Some(source), held, UnpublishedPermit::Pending),
        UnpublishedStep::ReadPermit
    ));
    assert!(matches!(
        unpublished_continuation(Some(source), held, UnpublishedPermit::Missing),
        UnpublishedStep::Refuse
    ));
    assert!(matches!(
        unpublished_continuation(Some(source), held, UnpublishedPermit::Observed(changed)),
        UnpublishedStep::Refuse
    ));
    assert!(matches!(
        unpublished_continuation(Some(source), held, UnpublishedPermit::Observed(held)),
        UnpublishedStep::Suspend
    ));
    for changed in [
        UnpublishedSource {
            recovery: false,
            ..source
        },
        UnpublishedSource {
            home: false,
            ..source
        },
        UnpublishedSource {
            suspended: false,
            ..source
        },
        UnpublishedSource {
            running: true,
            ..source
        },
    ] {
        assert!(!unpublished_source(Some(changed)));
        assert!(matches!(
            unpublished_continuation(Some(changed), held, UnpublishedPermit::Pending),
            UnpublishedStep::Refuse
        ));
    }
}

#[test]
fn provider_generation_requires_the_exact_suspended_binding() {
    let original = PublishedBinding {
        runtime: "runtime",
        generation: Some(7),
        boot: None,
        image: "old",
        bound_at: "at",
    };
    let state = OriginalProvider {
        operation: "op",
        validated: true,
        suspended: Some(original),
        provider_generation: 6,
    };
    assert_eq!(original_provider_generation("op", original, None), Some(7));
    assert_eq!(
        original_provider_generation("op", original, Some(state)),
        Some(6)
    );
    assert_eq!(
        original_provider_generation("other", original, Some(state)),
        None
    );
    for rejected in [
        OriginalProvider {
            validated: false,
            ..state
        },
        OriginalProvider {
            suspended: None,
            ..state
        },
        OriginalProvider {
            suspended: Some(PublishedBinding {
                boot: Some("boot"),
                ..original
            }),
            ..state
        },
        OriginalProvider {
            suspended: Some(PublishedBinding {
                bound_at: "other",
                ..original
            }),
            ..state
        },
    ] {
        assert_eq!(
            original_provider_generation("op", original, Some(rejected)),
            None
        );
    }
}

#[test]
fn launch_validation_refuses_in_the_store_order() {
    let authority = PermitAuthority {
        operation: "op",
        runtime: "rt",
        action: Resume,
        uid: Some("uid"),
    };
    let saved = PermitPin {
        transition: transition(),
        predecessor: Some(predecessor()),
    };
    let missing = PermitAuthority {
        uid: None,
        ..authority
    };
    assert!(matches!(
        validate_image_permit(missing, Err(43), None, 41),
        Err(43)
    ));
    assert!(matches!(
        validate_image_permit(missing, Ok(7), None, 41),
        Err(41)
    ));
    assert!(matches!(
        validate_image_permit(authority, Ok(7), None, 41),
        Ok(PermitValidation::Ready)
    ));
    assert!(matches!(
        validate_image_permit(authority, Ok(8), Some(saved), 41),
        Err(41)
    ));
    let Ok(PermitValidation::ReadHome {
        transition: known,
        source,
    }) = validate_image_permit(authority, Ok(7), Some(saved), 41)
    else {
        panic!("a matching launch must read the retained Home");
    };
    assert_eq!(known.operation, "op");
    assert_eq!(known.generation, 7);
    assert_eq!(source.home, "home");
    assert!(launch_source(known, source, "home", 8, "new", "target"));
    assert!(!launch_source(known, source, "other", 8, "new", "target"));
    let suspend = PermitPin {
        transition: TransitionPin {
            action: Suspend,
            ..transition()
        },
        predecessor: None,
    };
    assert!(matches!(
        validate_image_permit(
            PermitAuthority {
                action: Suspend,
                ..authority
            },
            Ok(7),
            Some(suspend),
            41
        ),
        Ok(PermitValidation::Ready)
    ));
}

#[test]
fn permit_replay_requires_exact_persisted_fields() {
    let saved = || PermitPin {
        transition: transition(),
        predecessor: Some(predecessor()),
    };
    assert!(exact_permit(saved(), saved()));
    for changed in [
        TransitionPin {
            operation: "other",
            ..transition()
        },
        TransitionPin {
            runtime: "other",
            ..transition()
        },
        TransitionPin {
            generation: 8,
            ..transition()
        },
        TransitionPin {
            action: Suspend,
            ..transition()
        },
        TransitionPin {
            uid: "other",
            ..transition()
        },
        TransitionPin {
            version: "2",
            ..transition()
        },
    ] {
        assert!(!exact_permit(
            saved(),
            PermitPin {
                transition: changed,
                predecessor: Some(predecessor())
            }
        ));
    }
    for changed in [
        LaunchSource {
            uid: "other",
            ..predecessor()
        },
        LaunchSource {
            version: "2",
            ..predecessor()
        },
        LaunchSource {
            generation: 8,
            ..predecessor()
        },
        LaunchSource {
            home: "other",
            ..predecessor()
        },
        LaunchSource {
            image: "other",
            ..predecessor()
        },
        LaunchSource {
            request: "other",
            ..predecessor()
        },
        LaunchSource {
            journal_recovery: true,
            ..predecessor()
        },
    ] {
        assert!(!exact_permit(
            saved(),
            PermitPin {
                transition: transition(),
                predecessor: Some(changed)
            }
        ));
    }
    assert!(!exact_permit(
        saved(),
        PermitPin {
            transition: transition(),
            predecessor: None
        }
    ));
}

#[test]
fn transition_must_name_its_exact_launch_or_stop() {
    let expected = || TransitionBinding {
        operation: "op",
        runtime: "rt",
        generation: 7,
        action: Resume,
        uid: "uid",
    };
    assert_eq!(
        permit_transition(expected(), transition(), Some(41)),
        Ok(Some(41))
    );
    assert_eq!(
        permit_transition::<u64>(expected(), transition(), None),
        Err(())
    );
    assert_eq!(
        permit_transition::<u64>(
            TransitionBinding {
                action: Suspend,
                ..expected()
            },
            TransitionPin {
                action: Suspend,
                ..transition()
            },
            None
        ),
        Ok(None)
    );
    for changed in [
        TransitionPin {
            operation: "other",
            ..transition()
        },
        TransitionPin {
            runtime: "other",
            ..transition()
        },
        TransitionPin {
            generation: 8,
            ..transition()
        },
        TransitionPin {
            action: Suspend,
            ..transition()
        },
        TransitionPin {
            uid: "other",
            ..transition()
        },
        TransitionPin {
            version: "",
            ..transition()
        },
    ] {
        assert_eq!(permit_transition(expected(), changed, Some(41)), Err(()));
    }
}

#[test]
fn launch_predecessor_is_the_stopped_generation() {
    assert!(launch_source(
        transition(),
        predecessor(),
        "home",
        7,
        "old",
        "new"
    ));
    assert!(!launch_source(
        transition(),
        predecessor(),
        "home",
        8,
        "old",
        "new"
    ));
    assert!(!launch_source(
        transition(),
        predecessor(),
        "other",
        7,
        "old",
        "new"
    ));
    assert!(launch_source(
        transition(),
        LaunchSource {
            image: "old",
            ..predecessor()
        },
        "home",
        8,
        "old",
        "new"
    ));
    for changed in [
        LaunchSource {
            uid: "other",
            ..predecessor()
        },
        LaunchSource {
            version: "2",
            ..predecessor()
        },
        LaunchSource {
            generation: 8,
            ..predecessor()
        },
        LaunchSource {
            home: "other",
            ..predecessor()
        },
        LaunchSource {
            image: "old",
            ..predecessor()
        },
    ] {
        assert!(!launch_source(
            transition(),
            changed,
            "home",
            7,
            "old",
            "new"
        ));
    }
}

use cma_operation_runner::fenced_timeout::image_update_rules::{
    anchor_reservation, permit_write, plan_permit_change, AnchorReservation, PermitChange,
    PermitEntry, PermitRevision, PermitWrite,
};

#[test]
fn stale_prior_never_replaces_a_newer_suspend() {
    let pin = PermitPin {
        transition: TransitionPin {
            action: Suspend,
            ..transition()
        },
        predecessor: None,
    };
    let next = PermitPin {
        transition: TransitionPin {
            version: "2",
            ..pin.transition
        },
        predecessor: None,
    };
    assert!(matches!(
        permit_write(None, None, None),
        PermitWrite::Replay
    ));
    assert!(matches!(
        permit_write(None, None, Some(pin)),
        PermitWrite::Insert
    ));
    assert!(matches!(
        permit_write(Some(pin), None, None),
        PermitWrite::Replay
    ));
    assert!(matches!(
        permit_write(Some(pin), None, Some(pin)),
        PermitWrite::Replay
    ));
    assert!(matches!(
        permit_write(Some(pin), None, Some(next)),
        PermitWrite::Superseded
    ));
    assert!(matches!(
        permit_write(None, Some(pin), Some(next)),
        PermitWrite::Superseded
    ));
    assert!(matches!(
        permit_write(Some(pin), Some(pin), None),
        PermitWrite::MissingProposal
    ));
    assert!(matches!(
        permit_write(Some(pin), Some(pin), Some(next)),
        PermitWrite::CheckReplacement
    ));
    assert!(matches!(
        permit_write(Some(next), Some(pin), Some(next)),
        PermitWrite::Superseded
    ));
}

#[test]
fn refresh_requires_the_exact_prior_and_a_still_open_suspend() {
    let old = PermitPin {
        transition: TransitionPin {
            action: Suspend,
            ..transition()
        },
        predecessor: None,
    };
    let next = PermitPin {
        transition: TransitionPin {
            version: "2",
            ..old.transition
        },
        predecessor: None,
    };
    let permit = |value, pin| Some(PermitEntry { value, pin });
    let select = |prior, proposed, rollback, validation| {
        plan_permit_change(
            PermitRevision {
                stored: permit(&17, old),
                prior: permit(&17, prior),
                proposed: permit(&18, proposed),
            },
            ImagePermitKind::SuspendTarget,
            true,
            None,
            LaterEffects {
                target_launch: true,
                rollback,
                anchor_launch: false,
            },
            validation,
        )
    };
    assert!(matches!(
        select(old, next, false, Ok(())),
        Ok(PermitChange::Replace {
            prior: &17,
            permit: &18,
            guard: RefreshGuard::BeforeRollback,
        })
    ));
    assert!(matches!(
        select(old, old, false, Ok(())),
        Ok(PermitChange::Replay(Some(&17)))
    ));
    assert!(matches!(select(old, old, false, Err(41)), Err(41)));
    assert!(matches!(
        select(old, next, true, Err(41)),
        Ok(PermitChange::Superseded)
    ));
    assert!(matches!(
        select(next, old, false, Err(41)),
        Ok(PermitChange::Superseded)
    ));
}

#[test]
fn target_read_keeps_the_original_fence_and_image() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        image_target_read, ImageTargetRead,
    };
    let target = ImageTargetRead {
        operation: "op",
        origin: 7,
        generation: 8,
        original_image: "old",
        rollback_image: Some("old"),
        immutable_target: true,
    };
    assert!(image_target_read("op", 7, 8, target));
    assert!(!image_target_read("other", 7, 8, target));
    assert!(!image_target_read("op", 9, 8, target));
    assert!(!image_target_read("op", 7, 9, target));
    for changed in [
        ImageTargetRead {
            rollback_image: None,
            ..target
        },
        ImageTargetRead {
            rollback_image: Some("new"),
            ..target
        },
        ImageTargetRead {
            immutable_target: false,
            ..target
        },
    ] {
        assert!(!image_target_read("op", 7, 8, changed));
    }
}

#[test]
fn anchor_replay_uses_the_first_absolute_deadline() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        reserve_anchor, stored_anchor, ReserveAnchor,
    };
    assert!(stored_anchor(8, 9, 1));
    assert!(!stored_anchor(8, 9, 0));
    assert!(!stored_anchor(8, 10, 1));
    assert!(!stored_anchor(u64::MAX, 0, 1));
    let retained = (9, 5000);
    let proposed = (9, 4000);
    assert!(matches!(
        reserve_anchor(None, proposed),
        ReserveAnchor::Insert((9, 4000))
    ));
    assert!(matches!(
        reserve_anchor(Some((retained, true)), proposed),
        ReserveAnchor::Replay((9, 5000))
    ));
    assert!(matches!(
        reserve_anchor(Some((retained, false)), proposed),
        ReserveAnchor::Refuse
    ));
}

#[test]
fn closed_launch_must_match_its_recorded_transition() {
    use cma_operation_runner::fenced_timeout::image_update_rules::closed_target;
    let saved = transition();
    assert!(closed_target(None, None));
    assert!(closed_target(Some(saved), Some(saved)));
    assert!(!closed_target(Some(saved), None));
    assert!(!closed_target(None, Some(saved)));
    for changed in [
        TransitionPin {
            operation: "another",
            ..saved
        },
        TransitionPin {
            runtime: "other",
            ..saved
        },
        TransitionPin {
            uid: "other",
            ..saved
        },
        TransitionPin {
            version: "2",
            ..saved
        },
        TransitionPin {
            generation: 8,
            ..saved
        },
        TransitionPin {
            action: Suspend,
            ..saved
        },
    ] {
        assert!(!closed_target(Some(saved), Some(changed)));
    }
}

#[test]
fn anchor_recheck_rejects_a_changed_reservation() {
    let leg = AnchorReservation {
        target: ImageIdentity {
            operation: "op",
            origin: 7,
            runtime: "rt",
            target_generation: 8,
        },
        suspended_generation: 8,
        closed_launch: Some(transition()),
        generation: 9,
        deadline: 99,
    };
    assert!(anchor_reservation(leg, Some(leg)));
    assert!(!anchor_reservation(leg, None));
    for changed in [
        AnchorReservation {
            generation: 10,
            ..leg
        },
        AnchorReservation {
            deadline: 100,
            ..leg
        },
        AnchorReservation {
            suspended_generation: 7,
            ..leg
        },
        AnchorReservation {
            closed_launch: None,
            ..leg
        },
        AnchorReservation {
            closed_launch: Some(TransitionPin {
                version: "2",
                ..transition()
            }),
            ..leg
        },
        AnchorReservation {
            target: ImageIdentity {
                origin: 8,
                ..leg.target
            },
            ..leg
        },
    ] {
        assert!(!anchor_reservation(leg, Some(changed)));
    }
}

use cma_operation_runner::fenced_timeout::image_update_rules::{
    active_image_binding, image_publication, memory_image_binding, ImagePublication,
    MemoryImageEvidence, MemoryImageWrite, PublishedBinding, ReopenBinding,
};

#[test]
fn rollback_receipts_preserve_the_original_failure() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        image_failure_write, image_rollback_failure, image_rollback_marker, ImageRollbackMarker,
    };
    use cma_operation_runner::fenced_timeout::RollbackCause;
    use OpExecPhase::{Executing, FencingRollback};

    let timeout = image_rollback_failure(RollbackCause::Deadline);
    assert_eq!(timeout.class, "runtime_update_failed");
    assert_eq!(timeout.detail, "the runtime image update timed out");
    for cause in [
        RollbackCause::EffectRefused,
        RollbackCause::CreateCredentialExpiry,
    ] {
        let failure = image_rollback_failure(cause);
        assert_eq!(failure.class, "terminal_validation");
        assert_eq!(failure.detail, "the runtime image update was refused");
    }
    assert!(matches!(
        image_rollback_marker(FencingRollback, Some(17)),
        ImageRollbackMarker::Keep
    ));
    assert!(matches!(
        image_rollback_marker(Executing, Some(17)),
        ImageRollbackMarker::Record(17)
    ));
    for phase in [Executing, FencingRollback] {
        assert!(matches!(
            image_rollback_marker(phase, None::<u64>),
            ImageRollbackMarker::RecordCause
        ));
    }
    let write = image_failure_write("new", "new", true, false, false, "time", "old").unwrap();
    assert_eq!(write.failed_at, "time");
    assert_eq!(write.observed_image, "old");
    for (request, started, completed, failed) in [
        ("other", true, false, false),
        ("new", false, false, false),
        ("new", true, true, false),
        ("new", true, false, true),
        ("new", true, true, true),
    ] {
        assert!(
            image_failure_write("new", request, started, completed, failed, "time", "old")
                .is_none()
        );
    }
}

#[test]
fn only_the_applied_terminal_write_can_commit() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        image_permit_stage, image_terminal_replay, image_terminal_stage, ImagePermitStage,
        ImageTerminalReplay, ImageTerminalStage,
    };
    assert_eq!(
        image_terminal_replay(ImageTerminalReplay::Displaced, true),
        Confirmed::Replayed(())
    );
    assert_eq!(
        image_terminal_replay(ImageTerminalReplay::Displaced, false),
        Confirmed::StaleFence
    );
    assert_eq!(
        image_terminal_replay(ImageTerminalReplay::NoStagedRow, true),
        Confirmed::Replayed(())
    );
    assert_eq!(
        image_terminal_replay(ImageTerminalReplay::NoStagedRow, false),
        Confirmed::Superseded
    );
    let permit = |result| image_permit_stage(Ok::<_, u64>(result));
    assert!(matches!(
        permit(Confirmed::Applied(Some(17))),
        ImagePermitStage::Commit(17)
    ));
    for result in [
        Confirmed::Applied(None),
        Confirmed::Replayed(Some(17)),
        Confirmed::Replayed(None),
        Confirmed::StaleFence,
        Confirmed::Superseded,
    ] {
        assert!(matches!(permit(result), ImagePermitStage::Abort(Ok(kept)) if kept == result));
    }
    assert!(matches!(
        image_permit_stage::<u64, _>(Err(41)),
        ImagePermitStage::Abort(Err(41))
    ));
    let staged = |result, value| image_terminal_stage(Ok::<_, u64>((result, value)));
    assert!(matches!(
        staged(Confirmed::Applied(()), Some(17)),
        ImageTerminalStage::Commit(17)
    ));
    assert!(matches!(
        staged(Confirmed::Replayed(()), Some(17)),
        ImageTerminalStage::Abort(Ok(Confirmed::Replayed(())))
    ));
    assert!(matches!(
        staged(Confirmed::Applied(()), None),
        ImageTerminalStage::Abort(Ok(Confirmed::Applied(())))
    ));
    assert!(matches!(
        staged(Confirmed::StaleFence, Some(17)),
        ImageTerminalStage::Abort(Ok(Confirmed::StaleFence))
    ));
    assert!(matches!(
        staged(Confirmed::Superseded, None),
        ImageTerminalStage::Abort(Ok(Confirmed::Superseded))
    ));
    assert!(matches!(
        image_terminal_stage::<u64, _>(Err(41)),
        ImageTerminalStage::Abort(Err(41))
    ));
}

#[test]
fn paused_receipt_uses_the_original_or_the_confirmed_anchor() {
    use cma_operation_runner::fenced_timeout::image_update_rules::paused_image_source;
    let original = PublishedBinding {
        generation: Some(7),
        image: "old",
        boot: Some("boot"),
        ..published()
    };
    let parked = PublishedBinding {
        generation: Some(9),
        boot: None,
        ..original
    };
    assert_eq!(paused_image_source(original, original, 9), Some(7));
    assert_eq!(paused_image_source(original, parked, 9), Some(9));
    for changed in [
        PublishedBinding {
            generation: Some(8),
            ..original
        },
        PublishedBinding {
            generation: None,
            ..original
        },
        PublishedBinding {
            boot: None,
            ..original
        },
        PublishedBinding {
            bound_at: "new",
            ..original
        },
        PublishedBinding {
            runtime: "other",
            ..parked
        },
        PublishedBinding {
            image: "new",
            ..parked
        },
    ] {
        assert_eq!(paused_image_source(original, changed, 9), None);
    }
}

#[test]
fn terminal_publication_requires_the_exact_parent() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        image_terminal_parent, ImageTerminalParent,
    };
    let current = ImageTerminalParent {
        sandbox: "sandbox",
        owner: "owner",
        revision: 7,
    };
    let next = ImageTerminalParent {
        revision: 8,
        ..current
    };
    assert!(image_terminal_parent(current, next, true, true));
    assert!(!image_terminal_parent(current, next, false, true));
    assert!(!image_terminal_parent(current, next, true, false));
    for changed in [
        ImageTerminalParent {
            sandbox: "foreign",
            ..next
        },
        ImageTerminalParent {
            owner: "foreign",
            ..next
        },
        ImageTerminalParent {
            revision: 9,
            ..next
        },
        current,
    ] {
        assert!(!image_terminal_parent(current, changed, true, true));
    }
    assert!(!image_terminal_parent(
        ImageTerminalParent {
            revision: u64::MAX,
            ..current
        },
        next,
        true,
        true,
    ));
}

#[test]
fn only_restoration_uses_the_anchor_deadline_as_a_write_guard() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        image_terminal_write, ImageTerminalLeg,
    };
    let target = image_terminal_write(
        ImageTerminalLeg::Target {
            generation: 8,
            image: "new",
        },
        None,
        8,
        false,
    )
    .unwrap();
    assert_eq!(
        (
            target.generation,
            target.image,
            target.rollback_deadline,
            target.anchor_deadline
        ),
        (8, "new", None, None)
    );
    let remembered = PublishedBinding {
        image: "old",
        ..published()
    };
    let paused = |dispatch_present, running| ImageTerminalLeg::Paused {
        generation: 9,
        deadline: 5000,
        original: "old",
        runtime: remembered.runtime,
        dispatch_present,
        running,
    };
    let parked = image_terminal_write(paused(false, false), Some(remembered), 9, false).unwrap();
    assert_eq!(
        (
            parked.generation,
            parked.image,
            parked.rollback_deadline,
            parked.anchor_deadline
        ),
        (9, "old", Some(5000), None)
    );
    let restored = image_terminal_write(
        ImageTerminalLeg::Restored {
            generation: 9,
            deadline: 5000,
            original: "old",
        },
        None,
        9,
        false,
    )
    .unwrap();
    assert_eq!(
        (
            restored.generation,
            restored.image,
            restored.rollback_deadline,
            restored.anchor_deadline
        ),
        (9, "old", Some(5000), Some(5000))
    );
    assert!(image_terminal_write(paused(false, false), None, 9, false).is_none());
    assert!(image_terminal_write(paused(false, false), Some(remembered), 8, false).is_none());
    assert!(image_terminal_write(paused(false, false), Some(remembered), 9, true).is_none());
    assert!(image_terminal_write(paused(true, false), Some(remembered), 9, false).is_none());
    assert!(image_terminal_write(paused(false, true), Some(remembered), 9, false).is_none());
}

#[test]
fn only_rollback_can_publish_paused() {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_publication_scope;
    for kind in [MajorOpKind::UpdateSandboxImage, MajorOpKind::ReviveSandbox] {
        for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
            for rollback in [false, true] {
                assert_eq!(
                    image_publication_scope(kind, phase, rollback),
                    kind == MajorOpKind::UpdateSandboxImage
                        && rollback == (phase == OpExecPhase::FencingRollback)
                );
            }
        }
    }
    use cma_sandbox_domain::status::SandboxStatus::{Active, Paused, Rotating};
    assert!(matches!(
        image_publication(false, Active),
        Some(ImagePublication::Target)
    ));
    assert!(matches!(
        image_publication(true, Active),
        Some(ImagePublication::Restored)
    ));
    assert!(matches!(
        image_publication(true, Paused),
        Some(ImagePublication::Paused)
    ));
    assert!(image_publication(false, Paused).is_none());
    assert!(image_publication(true, Rotating).is_none());
}

fn published() -> PublishedBinding<'static> {
    PublishedBinding {
        runtime: "rt",
        generation: Some(9),
        boot: Some("boot"),
        image: "new",
        bound_at: "time",
    }
}

#[test]
fn publication_requires_the_dispatched_receiver() {
    let receipt = || ReopenBinding {
        runtime: "rt",
        generation: 9,
        boot: "boot",
    };
    assert!(active_image_binding("new", 9, receipt(), Some(published())));
    assert!(!active_image_binding("new", 9, receipt(), None));
    assert!(!active_image_binding(
        "new",
        9,
        ReopenBinding {
            generation: 8,
            ..receipt()
        },
        Some(published())
    ));
    for binding in [
        PublishedBinding {
            runtime: "other",
            ..published()
        },
        PublishedBinding {
            generation: Some(8),
            ..published()
        },
        PublishedBinding {
            boot: Some("other"),
            ..published()
        },
        PublishedBinding {
            image: "old",
            ..published()
        },
    ] {
        assert!(!active_image_binding("new", 9, receipt(), Some(binding)));
    }
}

#[test]
fn memory_publication_requires_the_pinned_generation() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        memory_image_publication, MemoryImageRead, MemoryImageStep,
    };
    let bind = MemoryImageWrite::Bind(8);
    let retained = MemoryImageWrite::Retain;
    assert!(matches!(
        memory_image_publication(&bind, MemoryImageRead::Pending),
        MemoryImageStep::Bind(8)
    ));
    assert!(matches!(
        memory_image_publication(&bind, MemoryImageRead::Validated(true)),
        MemoryImageStep::Complete
    ));
    assert!(matches!(
        memory_image_publication(&bind, MemoryImageRead::Validated(false)),
        MemoryImageStep::Refuse
    ));
    assert!(matches!(
        memory_image_publication(&retained, MemoryImageRead::Pending),
        MemoryImageStep::Complete
    ));
    for plan in [&bind, &retained, &MemoryImageWrite::Refuse] {
        for completed in [false, true] {
            for exact in [false, true] {
                let step =
                    memory_image_publication(plan, MemoryImageRead::Finished { completed, exact });
                assert_eq!(
                    matches!(step, MemoryImageStep::Accept),
                    !matches!(plan, MemoryImageWrite::Refuse) && completed && exact
                );
            }
        }
    }
    let plan = |high_water, binding, attached, original, rollback_image, at| {
        memory_image_binding(
            MemoryImageEvidence {
                target: "new",
                source_generation: 8,
                high_water,
                original,
                rollback_image,
                at,
                resume_pause: false,
                needs_credential: false,
                quiescent: true,
                unpublished: false,
                valid_binding: true,
                retained_transition: false,
                provisioning: false,
            },
            binding,
            attached,
        )
    };
    assert!(matches!(
        plan(8, published(), None, Some("old"), Some("old"), "time"),
        MemoryImageWrite::Bind(9)
    ));
    assert!(matches!(
        plan(
            9,
            published(),
            Some(published()),
            None,
            Some("old"),
            "different"
        ),
        MemoryImageWrite::Retain
    ));
    for rejected in [
        plan(7, published(), None, Some("old"), Some("old"), "time"),
        plan(8, published(), None, None, Some("old"), "time"),
        plan(8, published(), None, Some("old"), Some("other"), "time"),
        plan(8, published(), None, Some("old"), Some("old"), "different"),
        plan(
            8,
            PublishedBinding {
                boot: None,
                ..published()
            },
            None,
            Some("old"),
            Some("old"),
            "time",
        ),
        plan(
            8,
            published(),
            Some(published()),
            Some("old"),
            Some("old"),
            "time",
        ),
    ] {
        assert!(matches!(rejected, MemoryImageWrite::Refuse));
    }
}

use cma_operation_runner::fenced_timeout::image_update_rules::{
    dispatch_phase, image_boot_ready, image_credential, RollbackFields,
};

#[test]
fn dispatch_binds_the_actual_receiver_and_fresh_boot() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        dispatch_predecessor, dispatch_receiver, DispatchCheck, DispatchIdentity,
    };
    let expected = DispatchIdentity {
        runtime: "rt",
        sandbox: "sandbox",
        generation: 8,
        home: "home",
    };
    let boot = "a".repeat(32);
    let uppercase = "A".repeat(32);
    assert!(dispatch_receiver(expected, expected, None, &boot, true));
    assert!(!dispatch_receiver(expected, expected, None, &boot, false));
    assert!(!dispatch_receiver(
        expected,
        expected,
        Some(&boot),
        &boot,
        true
    ));
    assert!(!dispatch_receiver(
        expected, expected, None, &uppercase, true
    ));
    assert!(!dispatch_receiver(
        expected,
        expected,
        None,
        &boot[..31],
        true
    ));
    for changed in [
        DispatchIdentity {
            runtime: "other",
            ..expected
        },
        DispatchIdentity {
            sandbox: "other",
            ..expected
        },
        DispatchIdentity {
            generation: 9,
            ..expected
        },
        DispatchIdentity {
            home: "other",
            ..expected
        },
    ] {
        assert!(!dispatch_receiver(expected, changed, None, &boot, true));
    }
    use OpExecPhase::{Executing, FencingRollback};
    assert!(matches!(
        dispatch_predecessor(Executing, true, &boot, None),
        DispatchCheck::Accept
    ));
    assert!(matches!(
        dispatch_predecessor(FencingRollback, true, &boot, None),
        DispatchCheck::ReadTarget
    ));
    assert!(matches!(
        dispatch_predecessor(FencingRollback, false, &boot, None),
        DispatchCheck::Refuse
    ));
    assert!(matches!(
        dispatch_predecessor(FencingRollback, true, &boot, Some(None)),
        DispatchCheck::Accept
    ));
    assert!(matches!(
        dispatch_predecessor(FencingRollback, true, &boot, Some(Some((true, &boot)))),
        DispatchCheck::Refuse
    ));
    assert!(matches!(
        dispatch_predecessor(FencingRollback, true, &boot, Some(Some((false, "prior")))),
        DispatchCheck::Refuse
    ));
    assert!(matches!(
        dispatch_predecessor(FencingRollback, true, &boot, Some(Some((true, "prior")))),
        DispatchCheck::Accept
    ));
}

#[test]
fn dispatch_replays_only_the_complete_stored_batch() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        dispatch_replay, dispatch_write, DispatchWrite,
    };
    let planned = (17, "request");
    assert!(matches!(
        dispatch_write(&planned, None),
        DispatchWrite::Insert(&(17, "request"))
    ));
    assert!(matches!(
        dispatch_write(&planned, Some(true)),
        DispatchWrite::CheckDeadline
    ));
    assert!(matches!(
        dispatch_write(&planned, Some(false)),
        DispatchWrite::Superseded
    ));
    assert_eq!(
        dispatch_replay(Ok::<_, u64>(true)),
        Ok(Confirmed::Replayed(()))
    );
    assert_eq!(
        dispatch_replay(Ok::<_, u64>(false)),
        Ok(Confirmed::Superseded)
    );
    assert_eq!(dispatch_replay(Err(41)), Err(41));
}

#[test]
fn rollback_probe_requires_the_closed_launch() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        unlaunched_image_source, UnlaunchedEvidence,
    };
    use OpExecPhase::{Executing, FencingRollback};
    for launch in [true, false] {
        for dispatch in [true, false] {
            for closed in [true, false] {
                let evidence = UnlaunchedEvidence {
                    target_launch: launch,
                    target_dispatch: dispatch,
                    closed_launch: closed,
                };
                assert!(unlaunched_image_source(Executing, evidence));
                assert_eq!(
                    unlaunched_image_source(FencingRollback, evidence),
                    closed || (!launch && !dispatch),
                );
            }
        }
    }
}

#[test]
fn only_idle_paused_agents_with_their_ready_worktrees_reopen() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        image_participant, image_participant_row, image_worktree, ImageParticipant,
    };
    use cma_sandbox_domain::status::{AgentStatus, WorktreeStatus};
    for read in [Ok(17), Err(41)] {
        assert_eq!(image_participant_row(255, 256, read), Some(read));
        assert_eq!(image_participant_row(256, 256, read), None);
    }
    let paused = ImageParticipant {
        owner: "owner",
        sandbox: "sandbox",
        status: AgentStatus::Paused,
        active_turn: false,
        turn_timeout: false,
    };
    assert!(image_participant("owner", "sandbox", paused));
    for altered in [
        ImageParticipant {
            status: AgentStatus::Ready,
            ..paused
        },
        ImageParticipant {
            owner: "other",
            ..paused
        },
        ImageParticipant {
            sandbox: "other",
            ..paused
        },
        ImageParticipant {
            active_turn: true,
            ..paused
        },
        ImageParticipant {
            turn_timeout: true,
            ..paused
        },
    ] {
        assert!(!image_participant("owner", "sandbox", altered));
    }
    assert!(image_worktree(
        WorktreeStatus::Ready,
        Some("agent"),
        "agent"
    ));
    assert!(!image_worktree(WorktreeStatus::Ready, None, "agent"));
    assert!(!image_worktree(
        WorktreeStatus::Ready,
        Some("other"),
        "agent"
    ));
    assert!(!image_worktree(
        WorktreeStatus::Removed,
        Some("agent"),
        "agent"
    ));
}

#[test]
fn publication_requires_current_credential_material() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        image_publication_material, ImageCredentialRead, ImageCredentialStep,
        ImagePublicationCredential,
    };
    let current = ImagePublicationCredential {
        identity_matches: true,
        unchanged: true,
        current: true,
        pending: false,
    };
    assert!(matches!(
        image_publication_material(current, ImageCredentialRead::Pending),
        ImageCredentialStep::CheckSource
    ));
    assert!(matches!(
        image_publication_material(current, ImageCredentialRead::Source(true)),
        ImageCredentialStep::CheckConnection
    ));
    assert!(matches!(
        image_publication_material(current, ImageCredentialRead::Connection(true)),
        ImageCredentialStep::Publish
    ));
    for read in [
        ImageCredentialRead::Source(false),
        ImageCredentialRead::Connection(false),
    ] {
        assert!(matches!(
            image_publication_material(current, read),
            ImageCredentialStep::Refuse
        ));
    }
    let foreign = ImagePublicationCredential {
        identity_matches: false,
        ..current
    };
    assert!(matches!(
        image_publication_material(foreign, ImageCredentialRead::Pending),
        ImageCredentialStep::Refuse
    ));
    for changed in [
        ImagePublicationCredential {
            unchanged: false,
            ..current
        },
        ImagePublicationCredential {
            current: false,
            ..current
        },
        ImagePublicationCredential {
            pending: true,
            ..current
        },
    ] {
        assert!(matches!(
            image_publication_material(changed, ImageCredentialRead::Connection(true)),
            ImageCredentialStep::Refuse
        ));
    }
}

#[test]
fn reopened_conversation_requires_the_exact_child_and_receipt() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        image_attachment, image_child_write, image_publication_roster, ImageAttachmentAgent,
        ImageAttachmentProof, ImageAttachmentTarget, ImageChildWrite,
    };
    use cma_sandbox_domain::status::AgentStatus;
    assert!(image_publication_roster(0, 0, true));
    assert!(image_publication_roster(2, 2, true));
    assert!(!image_publication_roster(2, 2, false));
    assert!(!image_publication_roster(2, 1, true));
    assert!(!image_publication_roster(2, 3, true));
    for status in [AgentStatus::Ready, AgentStatus::Paused] {
        let present = status == AgentStatus::Ready;
        for format in [None, Some(true), Some(false)] {
            assert!(matches!(
                image_child_write(status, !present, format),
                ImageChildWrite::Refuse
            ));
        }
        assert!(matches!(
            image_child_write(status, present, None),
            ImageChildWrite::ReadFormat
        ));
        assert!(matches!(
            image_child_write(status, present, Some(true)),
            ImageChildWrite::Retained
        ));
        assert!(matches!(
            image_child_write(status, present, Some(false)),
            ImageChildWrite::Legacy
        ));
    }
    let parent = ImageAttachmentTarget {
        owner: "owner",
        sandbox: "sandbox",
        operation: "op",
        fence: 7,
        slot: "agent",
        runtime: "runtime",
        boot: Some("boot"),
        generation: 9,
    };
    let child = ImageAttachmentAgent {
        kind: MajorOpKind::UpdateSandboxImage,
        operation: "op",
        previous: Some(6),
        owner: "owner",
        sandbox: "sandbox",
        status: AgentStatus::Ready,
        conversation: Some("conversation"),
        generation: Some(9),
    };
    let received = ImageAttachmentProof {
        slot: "agent",
        runtime: "runtime",
        boot: "boot",
        fence: 7,
        operation: "effect",
        conversation: "conversation",
    };
    assert_eq!(image_attachment(parent, child, received), Some(9));
    for (previous, next) in [(8, 9), (11, 12), (u64::MAX - 1, u64::MAX)] {
        let current = ImageAttachmentAgent {
            previous: Some(previous),
            generation: Some(next),
            ..child
        };
        assert_eq!(image_attachment(parent, current, received), Some(next));
    }
    for changed in [
        ImageAttachmentAgent {
            previous: None,
            ..child
        },
        ImageAttachmentAgent {
            previous: Some(0),
            ..child
        },
        ImageAttachmentAgent {
            previous: Some(u64::MAX),
            ..child
        },
        ImageAttachmentAgent {
            generation: Some(10),
            ..child
        },
        ImageAttachmentAgent {
            kind: MajorOpKind::ReviveSandbox,
            ..child
        },
        ImageAttachmentAgent {
            operation: "another",
            ..child
        },
        ImageAttachmentAgent {
            owner: "another",
            ..child
        },
        ImageAttachmentAgent {
            sandbox: "another",
            ..child
        },
        ImageAttachmentAgent {
            status: AgentStatus::Paused,
            ..child
        },
        ImageAttachmentAgent {
            conversation: None,
            ..child
        },
    ] {
        assert_eq!(image_attachment(parent, changed, received), None);
    }
    for changed in [
        ImageAttachmentProof {
            slot: "another",
            ..received
        },
        ImageAttachmentProof {
            runtime: "another",
            ..received
        },
        ImageAttachmentProof {
            boot: "another",
            ..received
        },
        ImageAttachmentProof {
            fence: 8,
            ..received
        },
        ImageAttachmentProof {
            operation: "",
            ..received
        },
        ImageAttachmentProof {
            conversation: "another",
            ..received
        },
    ] {
        assert_eq!(image_attachment(parent, child, changed), None);
    }
}

#[test]
fn executing_rejects_every_rollback_marker() {
    let evidence = |mask: u8| RollbackFields {
        cause: (mask & 1) != 0,
        reservation: (mask & 2) != 0,
        dispatch: (mask & 4) != 0,
        source_stop: (mask & 8) != 0,
        target_stop: (mask & 16) != 0,
        anchor_launch: (mask & 32) != 0,
        anchor_stop: (mask & 64) != 0,
    };
    for mask in 0..128 {
        assert_eq!(
            dispatch_phase(OpExecPhase::Executing, evidence(mask)),
            mask == 0
        );
        assert!(dispatch_phase(OpExecPhase::FencingRollback, evidence(mask)));
    }
}

#[test]
fn boot_requires_install_restore_and_fresh_identity() {
    assert!(image_boot_ready(true, false, None, "new"));
    assert!(image_boot_ready(true, false, Some("old"), "new"));
    assert!(!image_boot_ready(true, false, Some("same"), "same"));
    assert!(!image_boot_ready(false, false, None, "new"));
    assert!(!image_boot_ready(true, true, None, "new"));
}

#[test]
fn managed_credentials_cover_the_entire_leg() {
    assert!(image_credential(true, Some(2), 1_999));
    assert!(!image_credential(true, Some(2), 2_000));
    assert!(!image_credential(true, Some(2), 2_001));
    assert!(!image_credential(true, Some(2), -1));
    assert!(!image_credential(true, None, 1_999));
    assert!(image_credential(true, Some(u64::MAX), i64::MAX));
    assert!(image_credential(false, None, -1));
}

#[test]
fn rollback_marker_requires_the_admitted_image_and_never_moves_time_back() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        image_marker_clock, image_marker_target, ImageMarkerTarget,
    };
    let target = Some("target");
    assert!(matches!(
        image_marker_target(None, None),
        ImageMarkerTarget::Skip
    ));
    assert!(matches!(
        image_marker_target(None, target),
        ImageMarkerTarget::Skip
    ));
    assert!(matches!(
        image_marker_target(target, None),
        ImageMarkerTarget::Read
    ));
    assert!(matches!(
        image_marker_target(target, target),
        ImageMarkerTarget::Matched
    ));
    assert!(matches!(
        image_marker_target(target, Some("original")),
        ImageMarkerTarget::Disagrees
    ));
    for (sample, stored) in [
        ("2027-01-02T10:00:00Z", "2027-01-02T10:00:01Z"),
        ("2027-01-02T10:00:01Z", "2027-01-02T10:00:00Z"),
        ("2027-01-02T10:00:00.1Z", "2027-01-02T10:00:00Z"),
        ("a", "ab"),
        ("ab", "a"),
        ("α", "β"),
        ("", ""),
    ] {
        assert_eq!(image_marker_clock(sample, stored), sample.max(stored));
    }
    let sample = String::from("same");
    let stored = sample.clone();
    assert!(std::ptr::eq(
        image_marker_clock(&sample, &stored),
        stored.as_str()
    ));
}

#[test]
fn anchor_read_checks_scope_then_original_generation() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        image_anchor_read, ImageAnchorRead, ImageAnchorStep,
    };
    for leg in [None, Some(ImageLeg::Target)] {
        assert!(matches!(
            image_anchor_read(&leg, ImageAnchorRead::Scope),
            ImageAnchorStep::Conflict
        ));
        assert!(matches!(
            image_anchor_read(&leg, ImageAnchorRead::Original(None)),
            ImageAnchorStep::Conflict
        ));
    }
    let leg = Some(ImageLeg::Anchor);
    assert!(matches!(
        image_anchor_read(&leg, ImageAnchorRead::Scope),
        ImageAnchorStep::ReadTarget
    ));
    assert!(matches!(
        image_anchor_read(&leg, ImageAnchorRead::Original(None)),
        ImageAnchorStep::Corrupt
    ));
    assert!(matches!(
        image_anchor_read(&leg, ImageAnchorRead::Original(Some(0))),
        ImageAnchorStep::ReadSandbox
    ));
}

#[test]
fn anchor_replay_compares_finality_without_replacing_the_deadline() {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_anchor_replay;
    let stored = AnchorReservation {
        target: ImageIdentity {
            operation: "op",
            origin: 7,
            runtime: "rt",
            target_generation: 8,
        },
        suspended_generation: 8,
        closed_launch: Some(transition()),
        generation: 9,
        deadline: 99,
    };
    let shorter = AnchorReservation {
        deadline: 98,
        ..stored
    };
    assert!(image_anchor_replay(stored, shorter));
    assert!(!anchor_reservation(stored, Some(shorter)));
    for changed in [
        AnchorReservation {
            suspended_generation: 7,
            ..stored
        },
        AnchorReservation {
            closed_launch: None,
            ..stored
        },
        AnchorReservation {
            closed_launch: Some(TransitionPin {
                uid: "other",
                ..transition()
            }),
            ..stored
        },
        AnchorReservation {
            target: ImageIdentity {
                origin: 8,
                ..stored.target
            },
            ..stored
        },
        AnchorReservation {
            target: ImageIdentity {
                operation: "other",
                ..stored.target
            },
            ..stored
        },
    ] {
        assert!(!image_anchor_replay(stored, changed));
    }
}

#[test]
fn acknowledgement_matches_each_directory_in_dispatch_order() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        image_directories_match, image_publication_roster, ImageDirectory,
    };
    let original = ImageDirectory {
        home: "home",
        incarnation: "first",
        path: "/home/cma/work",
    };
    let replacement = ImageDirectory {
        incarnation: "second",
        ..original
    };
    let tail = ImageDirectory {
        path: "/home/cma/other",
        ..original
    };
    let dispatched = [original, replacement, tail];
    assert!(image_directories_match(&[], &[]));
    assert!(image_directories_match(&dispatched, &dispatched));
    for wrong in [
        [original, tail, replacement],
        [original, original, tail],
        [
            original,
            ImageDirectory {
                home: "foreign",
                ..replacement
            },
            tail,
        ],
        [
            original,
            ImageDirectory {
                path: "/home/cma/wrong",
                ..replacement
            },
            tail,
        ],
    ] {
        assert!(!image_publication_roster(
            0,
            0,
            image_directories_match(&wrong, &dispatched)
        ));
    }
    assert!(!image_directories_match(&dispatched[..2], &dispatched));
    assert!(!image_directories_match(&dispatched, &dispatched[..2]));
}

#[test]
fn only_an_absent_dispatch_reads_pending_directories() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        image_directory_source, ImageDirectorySource,
    };
    for list in [vec![], vec!["old", "new", "old"]] {
        let replay = image_directory_source::<_, &str>(Ok(Some(list.clone())));
        assert!(matches!(replay, Ok(ImageDirectorySource::Replay(saved)) if saved == list));
    }
    assert!(matches!(
        image_directory_source::<Vec<&str>, &str>(Ok(None)),
        Ok(ImageDirectorySource::ReadPending)
    ));
    assert!(matches!(
        image_directory_source::<Vec<&str>, &str>(Err("malformed")),
        Err("malformed")
    ));
}

#[test]
fn dispatch_receipt_matches_every_coordinate_and_directory() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        image_dispatch_match, ImageDispatch,
    };
    let stored = ImageDispatch {
        runtime: "runtime",
        sandbox: "sandbox",
        generation: 9,
        home: "home",
        boot: "boot",
        digest: "digest",
    };
    assert!(image_dispatch_match(stored, Some(stored), true));
    assert!(!image_dispatch_match(stored, None, true));
    assert!(!image_dispatch_match(stored, Some(stored), false));
    for changed in [
        ImageDispatch {
            runtime: "other",
            ..stored
        },
        ImageDispatch {
            sandbox: "other",
            ..stored
        },
        ImageDispatch {
            generation: 10,
            ..stored
        },
        ImageDispatch {
            home: "other",
            ..stored
        },
        ImageDispatch {
            boot: "other",
            ..stored
        },
        ImageDispatch {
            digest: "other",
            ..stored
        },
    ] {
        assert!(!image_dispatch_match(stored, Some(changed), true));
    }
}

#[test]
fn replay_keeps_the_exact_leg_and_proof() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        image_replay_leg, image_replay_proof,
    };
    let target = image_replay_leg(false);
    assert_eq!(target.phase, "executing");
    assert_eq!(target.dispatch, "op_image_update_target_dispatch");
    let anchor = image_replay_leg(true);
    assert_eq!(anchor.phase, "fencing_rollback");
    assert_eq!(anchor.dispatch, "op_image_update_anchor_dispatch");

    assert_eq!(image_replay_proof::<u64>(None), Ok(None));
    assert_eq!(image_replay_proof(Some((73, true))), Ok(Some(73)));
    assert_eq!(image_replay_proof(Some((73, false))), Err(()));
}

#[test]
fn memory_publication_compares_the_complete_parent_only_after_completion() {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_memory_parent;
    let expected = ("sandbox", "owner", 41, "runtime", "home");
    let mut compared = false;
    assert!(!image_memory_parent(false, &expected, &expected, |_, _| {
        panic!("incomplete publication cannot compare the proposed parent")
    }));
    assert!(image_memory_parent(
        true,
        &expected,
        &expected,
        |left, right| {
            compared = true;
            left == right
        }
    ));
    assert!(compared);
    for changed in [
        ("other", "owner", 41, "runtime", "home"),
        ("sandbox", "other", 41, "runtime", "home"),
        ("sandbox", "owner", 42, "runtime", "home"),
        ("sandbox", "owner", 41, "other", "home"),
        ("sandbox", "owner", 41, "runtime", "other"),
    ] {
        assert!(!image_memory_parent(
            true,
            &expected,
            &changed,
            PartialEq::eq
        ));
    }
}

#[test]
fn terminal_replay_checks_the_exact_dispatch_and_pause_identity() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        image_replay_guard, image_required_dispatch, ImageReplayField, ImageReplayGuard,
    };
    assert_eq!(image_required_dispatch::<u64>(None), Err(()));
    assert_eq!(image_required_dispatch(Some((9, false))), Err(()));
    assert_eq!(image_required_dispatch(Some((9, true))), Ok(9));
    assert!(matches!(
        image_replay_guard::<u64>(ImageReplayField::Value(None)),
        ImageReplayGuard::WholeValue
    ));
    for number in [i64::MIN, 0, i64::MAX] {
        assert!(matches!(
            image_replay_guard::<u64>(ImageReplayField::Value(Some(number))),
            ImageReplayGuard::IntegerAndValue
        ));
    }
    assert!(matches!(
        image_replay_guard::<u64>(ImageReplayField::Pause(None)),
        ImageReplayGuard::Successor
    ));
    assert!(matches!(
        image_replay_guard(ImageReplayField::Pause(Some("notice"))),
        ImageReplayGuard::ExactPause("notice")
    ));
}

#[test]
fn publication_preserves_every_credential_coordinate() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        image_credential_ledger, ImageCredentialIdentity, ImageCredentialLedger, ImageServiceGrant,
        ImageServiceScope,
    };
    use cma_sandbox_domain::runtime_binding::RuntimeBinding;
    let runtime = RuntimeBinding {
        boot_id: Some("boot".into()),
        runtime_id: "runtime".into(),
        runtime_version: "image".into(),
        provision_generation: Some(8),
        bound_at: "bound".into(),
    };
    let grant = ImageServiceGrant {
        services: &["a", "b"],
        authorized_by: "owner",
        authorized_at: "grant",
        floor: 4,
    };
    let scope = ImageServiceScope {
        revision: 7,
        services: &["a", "b"],
        connection: Some(("a", "one")),
        authorized_by: "owner",
        authorized_at: "scope",
        floor: 5,
        runtime: &runtime,
        runtime_services: &["a"],
    };
    let original = ImageCredentialLedger {
        reaches: &["a", "b"],
        grants: &[grant],
        scope: Some(scope),
        key_generation: 9,
        delivered: true,
        revoke_debt: &[("first", "when"), ("second", "later")],
        sign_in: 2,
    };
    let identity = ImageCredentialIdentity {
        source: true,
        current: true,
        pending: true,
    };
    assert!(image_credential_ledger(original, original, identity));
    for mismatch in [
        ImageCredentialIdentity {
            source: false,
            ..identity
        },
        ImageCredentialIdentity {
            current: false,
            ..identity
        },
        ImageCredentialIdentity {
            pending: false,
            ..identity
        },
    ] {
        assert!(!image_credential_ledger(original, original, mismatch));
    }
    for changed in [
        ImageCredentialLedger {
            reaches: &["b", "a"],
            ..original
        },
        ImageCredentialLedger {
            grants: &[],
            ..original
        },
        ImageCredentialLedger {
            scope: None,
            ..original
        },
        ImageCredentialLedger {
            key_generation: 10,
            ..original
        },
        ImageCredentialLedger {
            delivered: false,
            ..original
        },
        ImageCredentialLedger {
            sign_in: 1,
            ..original
        },
        ImageCredentialLedger {
            revoke_debt: &[("first", "when"), ("second", "other")],
            ..original
        },
        ImageCredentialLedger {
            revoke_debt: &[("second", "later"), ("first", "when")],
            ..original
        },
    ] {
        assert!(!image_credential_ledger(original, changed, identity));
    }
    for changed in [
        ImageServiceGrant {
            services: &["b", "a"],
            ..grant
        },
        ImageServiceGrant {
            authorized_by: "other",
            ..grant
        },
        ImageServiceGrant {
            authorized_at: "later",
            ..grant
        },
        ImageServiceGrant { floor: 3, ..grant },
    ] {
        let grants = [changed];
        let proposed = ImageCredentialLedger {
            grants: &grants,
            ..original
        };
        assert!(!image_credential_ledger(original, proposed, identity));
    }
    let replacement = RuntimeBinding {
        bound_at: "later".into(),
        ..runtime.clone()
    };
    for changed in [
        ImageServiceScope {
            revision: 8,
            ..scope
        },
        ImageServiceScope {
            services: &["a"],
            ..scope
        },
        ImageServiceScope {
            connection: None,
            ..scope
        },
        ImageServiceScope {
            connection: Some(("a", "two")),
            ..scope
        },
        ImageServiceScope {
            connection: Some(("b", "one")),
            ..scope
        },
        ImageServiceScope {
            authorized_by: "other",
            ..scope
        },
        ImageServiceScope {
            authorized_at: "other",
            ..scope
        },
        ImageServiceScope { floor: 6, ..scope },
        ImageServiceScope {
            runtime: &replacement,
            ..scope
        },
        ImageServiceScope {
            runtime_services: &["b"],
            ..scope
        },
    ] {
        let proposed = ImageCredentialLedger {
            scope: Some(changed),
            ..original
        };
        assert!(!image_credential_ledger(original, proposed, identity));
    }
}

#[test]
fn adapter_and_store_failures_preserve_the_original_worker_disposition() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        image_effect_failure, image_failure_origin, ImageEffectDecision, ImageEffectFailure,
        ImageFailureOrigin,
    };
    for origin in [
        ImageFailureOrigin::AdapterStaleFence,
        ImageFailureOrigin::StoreConflict,
        ImageFailureOrigin::StoreNotFound,
    ] {
        let failure = image_failure_origin(origin);
        assert!(matches!(image_effect_failure(failure, false), ImageEffectDecision::CustodyLost));
        assert!(matches!(image_effect_failure(failure, true), ImageEffectDecision::CustodyLost));
    }
    for origin in [ImageFailureOrigin::AdapterUnavailable, ImageFailureOrigin::StoreUnavailable] {
        let failure = image_failure_origin(origin);
        assert!(matches!(failure, ImageEffectFailure::Unavailable));
        assert!(matches!(image_effect_failure(failure, false), ImageEffectDecision::RetryAfterSeconds(1)));
    }
    for origin in [
        ImageFailureOrigin::AdapterRuntimeTargetStartupExited,
        ImageFailureOrigin::AdapterRuntimeStartupHold,
        ImageFailureOrigin::AdapterAccessRevoked,
        ImageFailureOrigin::AdapterNativeClaimNotReady,
        ImageFailureOrigin::StoreCorrupt,
        ImageFailureOrigin::StoreRetainedRuntimeUnverified,
        ImageFailureOrigin::StoreTransactionCleanupCapacityExhausted,
    ] {
        let failure = image_failure_origin(origin);
        assert!(matches!(failure, ImageEffectFailure::Refused));
        assert!(matches!(image_effect_failure(failure, false), ImageEffectDecision::Fatal));
        assert!(matches!(image_effect_failure(failure, true), ImageEffectDecision::RetryAfterSeconds(1)));
    }
}

#[test]
fn immutable_target_rejects_malformed_names_and_bad_digests() {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_immutable_target;
    assert!(!image_immutable_target(None));
    assert!(!image_immutable_target(Some((b"repo", false))));
    for name in ["a", "Z", "0", "Registry.example:5000/a_b/c-d", "a..b", "a::b"] {
        assert!(image_immutable_target(Some((name.as_bytes(), true))));
    }
    for name in [
        "", "/a", "a/", "a//b", "a://b", "@a", "a@b", "a b", "a\\b", "aé", "a\n",
        ".a", "a.", "-a", "a-", "_a", "a_", ":a", "a:",
    ] {
        assert!(!image_immutable_target(Some((name.as_bytes(), true))));
    }
    assert!(image_immutable_target(Some((&[b'a'; 2_048], true))));
    assert!(!image_immutable_target(Some((&[b'a'; 2_049], true))));
}

#[test]
fn quiescence_write_requires_the_current_fence_and_strict_server_clock() {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_recovery_guard;
    use cma_sandbox_domain::lease::OpExecPhase;
    assert!(image_recovery_guard(false, "sandbox", 7).is_none());
    let guard = image_recovery_guard(true, "sandbox", 8).unwrap();
    assert_eq!(guard.sandbox, "sandbox");
    assert_eq!(guard.fence, 8);
    assert_eq!(guard.phase, OpExecPhase::Executing);
    assert_eq!(guard.status, "rotating");
    assert_eq!(guard.comparison, "$lt");
    assert_eq!(guard.clock, "$$NOW");
    assert_eq!(guard.deadline, "$op_lease.deadline_at_ms");
}

#[test]
fn terminal_failure_preserves_the_first_cause() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        image_terminal_failure, ImageTerminalFailure,
    };
    use cma_operation_runner::fenced_timeout::RollbackCause;
    assert!(matches!(
        image_terminal_failure(Some("original"), RollbackCause::Deadline),
        ImageTerminalFailure::Retain("original")
    ));
    assert!(matches!(
        image_terminal_failure::<u64>(None, RollbackCause::EffectRefused),
        ImageTerminalFailure::Record(RollbackCause::EffectRefused)
    ));
    assert!(matches!(
        image_terminal_failure::<u64>(None, RollbackCause::Deadline),
        ImageTerminalFailure::Record(RollbackCause::Deadline)
    ));
}

#[test]
fn recorded_rollback_requires_an_actual_string_field() {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_recorded_rollback;
    assert_eq!(image_recorded_rollback::<u64>(Err(1)), None);
    assert_eq!(image_recorded_rollback::<u64>(Err(2)), None);
    assert_eq!(image_recorded_rollback::<u64>(Ok("")), Some(""));
    assert_eq!(image_recorded_rollback::<u64>(Ok("existing")), Some("existing"));
}

#[test]
fn parked_failure_needs_the_same_raw_lease_and_valid_time() {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_park_failure;
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
    let lease = ActiveOpLease::successor(
        None,
        "operation".into(),
        MajorOpKind::UpdateSandboxImage,
        "holder".into(),
        50,
    )
    .unwrap();
    let target = Some("image");
    assert!(image_park_failure(
        target,
        Some(&lease),
        &lease,
        false,
        true
    ));
    assert!(image_park_failure(target, Some(&lease), &lease, true, true));
    assert!(!image_park_failure(None, Some(&lease), &lease, false, true));
    assert!(!image_park_failure(target, None, &lease, false, true));
    assert!(!image_park_failure(
        target,
        Some(&lease),
        &lease,
        false,
        false
    ));
    let mut renewed = lease.clone();
    renewed.lease_until_ms += 1;
    assert!(!image_park_failure(
        target,
        Some(&renewed),
        &lease,
        false,
        true
    ));
    assert!(!image_park_failure(
        target,
        Some(&lease),
        &renewed,
        false,
        true
    ));
    let mut explicit_origin = lease.take_over("second".into(), 50).unwrap();
    explicit_origin.owner_member = lease.owner_member.clone();
    explicit_origin.op_fence = lease.op_fence;
    assert!(!image_park_failure(
        target,
        Some(&explicit_origin),
        &lease,
        false,
        true
    ));
    let mut rollback = lease;
    rollback.phase = OpExecPhase::FencingRollback;
    assert!(image_park_failure(
        target,
        Some(&rollback),
        &rollback,
        false,
        true
    ));
    assert!(!image_park_failure(
        target,
        Some(&rollback),
        &rollback,
        true,
        true
    ));
}

#[test]
fn receiver_home_requires_the_original_claim_or_an_unclaimed_local_volume() {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_home_claim;
    for pool in [false, true] {
        for checked in [None, Some(false), Some(true)] {
            assert_eq!(image_home_claim(false, false, pool, checked), !pool);
            assert!(!image_home_claim(true, false, pool, checked));
            assert!(!image_home_claim(false, true, pool, checked));
            assert_eq!(image_home_claim(true, true, pool, checked), checked == Some(true));
        }
    }
}

#[test]
fn receiver_home_identity_preserves_only_the_successful_observation() {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_home_identity;
    assert_eq!(image_home_identity::<&str, _>(Err("missing")), None);
    assert_eq!(image_home_identity::<_, &str>(Ok("identity")), Some("identity"));
    assert_eq!(image_home_identity::<_, &str>(Ok("")), Some(""));
}

#[test]
fn recovery_uses_observed_then_reserved_then_source_generation() {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_provider_generation;
    assert_eq!(image_provider_generation(Some(3), Some(2), 1), 3);
    assert_eq!(image_provider_generation(Some(0), None, 1), 0);
    assert_eq!(image_provider_generation(None, Some(2), 1), 2);
    assert_eq!(image_provider_generation(None, None, 1), 1);
}

#[test]
fn recovery_floor_advances_only_after_quiescence() {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_recovery_floor;
    for quiesced in [false, true] {
        assert!(image_recovery_floor(2, 1, 2, quiesced, false, true, 0));
        assert!(!image_recovery_floor(1, 1, 2, quiesced, false, true, 0));
        assert!(!image_recovery_floor(3, 1, 2, quiesced, false, true, 0));
        assert!(!image_recovery_floor(2, 1, 2, quiesced, true, true, 0));
        assert!(!image_recovery_floor(2, 1, 2, quiesced, false, false, 0));
        assert!(!image_recovery_floor(2, 1, 2, quiesced, false, true, 1));
        assert_eq!(image_recovery_floor(2, 1, 3, quiesced, false, true, 0), quiesced);
    }
}

#[test]
fn recovery_reservation_requires_the_exact_previous_revive() {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_recovery_predecessor;
    use cma_sandbox_domain::lease::ActiveOpLease;
    let mut old = ActiveOpLease::successor(
        None, "old".into(), MajorOpKind::ReviveSandbox, "worker".into(), 50,
    ).unwrap();
    let current = ActiveOpLease::successor(
        Some(&old), "update".into(), MajorOpKind::UpdateSandboxImage, "worker".into(), 50,
    ).unwrap();
    let held = Some("old");
    assert!(image_recovery_predecessor(held, Some(&old), Some(&current)));
    assert!(image_recovery_predecessor(None, None, None));
    assert!(!image_recovery_predecessor(None, Some(&old), Some(&current)));
    assert!(!image_recovery_predecessor(held, None, Some(&current)));
    assert!(!image_recovery_predecessor(held, Some(&old), None));
    assert!(!image_recovery_predecessor(Some("other"), Some(&old), Some(&current)));
    let takeover = current.take_over("new".into(), 50).unwrap();
    assert!(image_recovery_predecessor(held, Some(&old), Some(&takeover)));
    old.phase = OpExecPhase::FencingRollback;
    assert!(!image_recovery_predecessor(held, Some(&old), Some(&current)));
    old.phase = OpExecPhase::Executing;
    old.op_fence = u64::MAX;
    assert!(!image_recovery_predecessor(held, Some(&old), Some(&current)));
}

#[test]
fn provider_plan_requires_an_object_and_checks_the_serialized_size() {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_plan_size;
    assert!(!image_plan_size(None, None));
    assert!(!image_plan_size(Some(0), None));
    assert!(image_plan_size(Some(1), None));
    assert!(image_plan_size(Some(1), Some(65_536)));
    assert!(!image_plan_size(Some(1), Some(65_537)));
    assert!(!image_plan_size(None, Some(1)));
}

#[test]
fn provider_plan_must_be_required_and_keep_its_exact_digest() {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_plan_digest;
    assert!(image_plan_digest(true, "plan", Some("plan")));
    assert!(!image_plan_digest(false, "plan", Some("plan")));
    assert!(!image_plan_digest(true, "plan", None));
    assert!(!image_plan_digest(true, "plan", Some("changed")));
}

#[test]
fn recovery_requires_every_parent_and_profile_coordinate() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{image_recovery_identity, ImageRecoveryIdentity};
    let same = ImageRecoveryIdentity { sandbox: "sandbox", owner: "owner", profile: "profile", revision: 2, digest: "digest" };
    assert!(image_recovery_identity(same, same));
    for other in [
        ImageRecoveryIdentity { sandbox: "changed", ..same },
        ImageRecoveryIdentity { owner: "changed", ..same },
        ImageRecoveryIdentity { profile: "changed", ..same },
        ImageRecoveryIdentity { revision: 3, ..same },
        ImageRecoveryIdentity { digest: "changed", ..same },
    ] {
        assert!(!image_recovery_identity(same, other));
    }
}

#[test]
fn recovery_history_keeps_all_agent_conversation_pairs_without_duplicates() {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_history_set;
    let rows = [("a", "one"), ("b", "two")];
    assert!(image_history_set(&rows, &rows, 2));
    assert!(!image_history_set(&rows, &rows, 3));
    assert!(!image_history_set(&rows, &rows[1..], 1));
    assert!(!image_history_set(&rows, &[("a", "two"), ("b", "one")], 2));
    assert!(!image_history_set(&rows, &[("a", "one"), ("c", "two")], 2));
    assert!(image_history_set(&[], &[], 0));
}

#[test]
fn quiescence_receipt_keeps_the_complete_admitted_source() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{image_recovery_receipt, ImageRecoveryPin};
    let admitted = ImageRecoveryPin { operation: "op", runtime: "worker", generation: 1, home: "home", boot: Some("boot"), digest: "sha" };
    assert!(image_recovery_receipt(admitted, admitted, true, Some(1)));
    assert!(!image_recovery_receipt(admitted, admitted, false, Some(1)));
    assert!(!image_recovery_receipt(admitted, admitted, true, None));
    for receipt in [
        ImageRecoveryPin { operation: "other", ..admitted },
        ImageRecoveryPin { runtime: "other", ..admitted },
        ImageRecoveryPin { generation: 2, ..admitted },
        ImageRecoveryPin { home: "other", ..admitted },
        ImageRecoveryPin { boot: None, ..admitted },
        ImageRecoveryPin { boot: Some("other"), ..admitted },
        ImageRecoveryPin { digest: "other", ..admitted },
    ] {
        assert!(!image_recovery_receipt(admitted, receipt, true, Some(1)));
    }
    let unbooted = ImageRecoveryPin { boot: None, ..admitted };
    assert!(image_recovery_receipt(unbooted, unbooted, true, Some(1)));
}

#[test]
fn unpublished_binding_preserves_the_original_boot_and_empty_source_exception() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{image_unpublished_binding, ImageRecoveryPin, PublishedBinding};
    let pin = ImageRecoveryPin { operation: "op", runtime: "runtime", generation: 1, home: "home", boot: None, digest: "sha" };
    let bound = PublishedBinding { runtime: "runtime", generation: Some(1), boot: Some("old"), image: "image", bound_at: "at" };
    let matches = |pin, absent, count, suspended| image_unpublished_binding(pin, "op", 1, "home", absent, count, suspended);
    assert!(matches(pin, true, 0, Some(bound)));
    assert!(!matches(pin, false, 0, Some(bound)));
    assert!(!matches(pin, true, 1, Some(bound)));
    let booted = ImageRecoveryPin { boot: Some("old"), ..pin };
    assert!(matches(booted, false, 1, Some(bound)));
    assert!(matches(booted, false, 1, Some(PublishedBinding { boot: None, ..bound })));
    assert!(!matches(booted, false, 1, Some(PublishedBinding { boot: Some("changed"), ..bound })));
    assert!(!matches(booted, false, 1, Some(PublishedBinding { generation: None, ..bound })));
    assert!(!matches(booted, false, 1, Some(PublishedBinding { runtime: "changed", ..bound })));
}

#[test]
fn recovery_progress_requires_the_suspended_source_until_a_valid_receipt() {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_recovery_progress;
    let pending = |current, suspended, provision, floor, booted| {
        image_recovery_progress(2, None, current, suspended, provision, floor, 1, booted)
    };
    assert!(pending(false, true, false, 1, true));
    assert!(pending(false, true, false, 2, false));
    assert!(!pending(false, true, false, 2, true));
    assert!(!pending(false, true, false, 0, false));
    assert!(!pending(true, true, false, 1, true));
    assert!(!pending(false, false, false, 1, true));
    assert!(!pending(false, true, true, 1, true));
    for (receipt, expected) in [(None, false), (Some(1), false), (Some(2), true), (Some(3), true)] {
        assert_eq!(image_recovery_progress(2, Some(receipt), true, false, true, 9, 1, true), expected);
    }
}

#[test]
fn legacy_rollback_is_settled_only_after_the_original_operation_has_ended() {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_request_settled;
    let pending = Some((false, true, true, false));
    assert!(image_request_settled(SandboxStatus::Active, false, true, pending));
    assert!(image_request_settled(SandboxStatus::Paused, false, true, pending));
    assert!(!image_request_settled(SandboxStatus::Rotating, false, true, pending));
    assert!(!image_request_settled(SandboxStatus::Active, true, true, pending));
    assert!(!image_request_settled(SandboxStatus::Active, false, false, pending));
    assert!(!image_request_settled(SandboxStatus::Active, false, true, Some((false, false, true, false))));
    assert!(!image_request_settled(SandboxStatus::Active, false, true, Some((false, true, false, false))));
    assert!(!image_request_settled(SandboxStatus::Active, false, true, Some((false, true, true, true))));
    assert!(image_request_settled(SandboxStatus::Rotating, true, false, Some((true, false, false, false))));
    assert!(image_request_settled(SandboxStatus::Rotating, true, false, None));
}

#[test]
fn admitted_image_is_the_started_open_request_on_a_rotating_parent() {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_admitted_target;
    let started = Some(("image", true));
    assert_eq!(image_admitted_target(SandboxStatus::Rotating, true, started), Some("image"));
    assert_eq!(image_admitted_target(SandboxStatus::Rotating, false, started), None);
    assert_eq!(image_admitted_target(SandboxStatus::Active, true, started), None);
    assert_eq!(image_admitted_target(SandboxStatus::Rotating, true, Some(("image", false))), None);
    assert_eq!(image_admitted_target(SandboxStatus::Rotating, true, None), None);
}

#[test]
fn replacement_binding_keeps_the_handle_and_changes_generation_and_boot() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{image_resumed_binding, PublishedBinding};
    let old = PublishedBinding { runtime: "same", image: "old", generation: Some(1), boot: Some("first"), bound_at: "at" };
    let fresh = PublishedBinding { generation: Some(2), boot: Some("second"), ..old };
    assert!(image_resumed_binding(None, None, old));
    assert!(image_resumed_binding(Some(old), None, fresh));
    assert!(image_resumed_binding(Some(old), Some("new"), PublishedBinding { image: "new", ..fresh }));
    assert!(!image_resumed_binding(Some(old), Some("new"), fresh));
    assert!(image_resumed_binding(Some(PublishedBinding { generation: None, boot: None, ..old }), None, fresh));
    for bad in [
        PublishedBinding { runtime: "other", ..fresh },
        PublishedBinding { image: "new", ..fresh },
        PublishedBinding { generation: None, ..fresh },
        PublishedBinding { generation: Some(1), ..fresh },
        PublishedBinding { generation: Some(0), ..fresh },
        PublishedBinding { boot: None, ..fresh },
        PublishedBinding { boot: old.boot, ..fresh },
    ] {
        assert!(!image_resumed_binding(Some(old), None, bad));
    }
}

#[test]
fn publication_only_completes_the_request_for_the_installed_image() {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_publication_target;
    assert_eq!(image_publication_target::<u64>(None, None), Ok(None));
    assert_eq!(image_publication_target::<u64>(None, Some("installed")), Ok(None));
    assert_eq!(image_publication_target(Some(("new", 3)), Some("new")), Ok(Some(3)));
    assert_eq!(image_publication_target(Some(("new", 3)), Some("old")), Err(()));
    assert_eq!(image_publication_target(Some(("new", 3)), None), Err(()));
}

#[test]
fn publication_requires_the_approved_journal_generation_and_boot() {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_publication_policy;
    let transition = Some((true, 2));
    let observed = Some((true, 2, "boot"));
    assert!(image_publication_policy(None, None, None));
    assert!(image_publication_policy(transition, observed, Some("boot")));
    assert!(!image_publication_policy(transition, None, Some("boot")));
    assert!(!image_publication_policy(transition, observed, None));
    assert!(!image_publication_policy(transition, observed, Some("other")));
    assert!(!image_publication_policy(transition, Some((true, 1, "boot")), Some("boot")));
    assert!(!image_publication_policy(transition, Some((false, 2, "boot")), Some("boot")));
}

#[test]
fn memory_publication_needs_all_three_original_inputs() {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_memory_source;
    let target = Some("new");
    let home = Some("home");
    let binding = Some("runtime");
    assert_eq!(image_memory_source(target, home, binding), Some(("new", "home", "runtime")));
    assert_eq!(image_memory_source(None, home, binding), None);
    assert_eq!(image_memory_source(target, None, binding), None);
    assert_eq!(image_memory_source(target, home, None), None);
}

#[test]
fn recovery_quiescence_requires_both_live_clocks_and_the_exact_worker() {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_quiescence_write;
    use cma_sandbox_domain::lease::ActiveOpLease;
    let mut lease = ActiveOpLease::successor(
        None, "op".into(), MajorOpKind::UpdateSandboxImage, "worker".into(), 0,
    ).unwrap();
    let allowed = |lease: &ActiveOpLease, now, updated, completed| {
        image_quiescence_write(lease, "worker", 1, "op", now, updated, completed, false, true, false)
    };
    let time = Some(1);
    assert!(allowed(&lease, 1, time, time));
    assert!(!allowed(&lease, u64::MAX, time, time));
    assert!(!allowed(&lease, 1, None, time));
    assert!(!allowed(&lease, 1, time, None));
    assert!(!allowed(&lease, 1, Some(2), time));
    assert!(!allowed(&lease, 1, time, Some(2)));
    assert!(!image_quiescence_write(&lease, "other", 1, "op", 1, time, time, false, true, false));
    assert!(!image_quiescence_write(&lease, "worker", 2, "op", 1, time, time, false, true, false));
    lease.lease_until_ms = 1000;
    assert!(!allowed(&lease, 1, time, time));
    lease.lease_until_ms = 1001;
    lease.deadline_at_ms = 1000;
    assert!(!allowed(&lease, 1, time, time));
    lease.deadline_at_ms = 1001;
    assert!(allowed(&lease, 1, time, time));
    lease.phase = OpExecPhase::FencingRollback;
    assert!(!allowed(&lease, 1, time, time));
}

#[test]
fn known_quiescence_accepts_only_the_original_complete_receipt() {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_quiescence_replay;
    assert!(image_quiescence_replay(None));
    assert!(image_quiescence_replay(Some(true)));
    assert!(!image_quiescence_replay(Some(false)));
}

#[test]
fn only_nine_provider_observations_are_transient_during_original_recovery() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{image_recovery_retryable, ImageFailureOrigin::*};
    for origin in [
        AdapterNativeClaimNotReady, AdapterRuntimeStartupHold, AdapterUnavailable,
        AdapterRuntimeCapacity, AdapterTransactionCleanupCapacityExhausted, AdapterAtCapacity,
        AdapterInputAuthorityUnavailable, AdapterPromptNotWritten, AdapterRuntimeLedgerHold,
    ] {
        assert!(image_recovery_retryable(origin));
    }
    for origin in [
        AdapterDesktopStarting, AdapterDesktopFailed, AdapterRejected,
        AdapterInitializeWorkspaceDiscarded, AdapterAdmittedSandboxSpecDrift,
        AdapterNativePoolConfigurationDrift, AdapterNativePoolBindingUidMismatch,
        AdapterNativePoolTargetWatermarkDrift, AdapterNativePoolTargetSuperseded,
        AdapterNativePoolDrainUnrecordedClaim, AdapterNativePoolDrainAttachedMember,
        AdapterNativePoolDefinitionAbsent, AdapterAccessRevoked, AdapterStaleFence,
        AdapterSkillUpgradeRefused, AdapterOperationIdentityConflict, AdapterUnsupported,
        AdapterRuntimeContractMismatch, AdapterRuntimeTargetStartupExited,
    ] {
        assert!(!image_recovery_retryable(origin));
    }
}

#[test]
fn recovery_retry_respects_the_original_budgets_and_nanosecond_cap() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{image_recovery_schedule, ImageFailureOrigin, ImageRecoverySchedule};
    for (origin, budget) in [(ImageFailureOrigin::StoreCorrupt, 3), (ImageFailureOrigin::StoreUnavailable, 12)] {
        for attempt in 0..budget {
            let delay = 17u128 << attempt.min(4);
            assert!(matches!(image_recovery_schedule(origin, attempt, 17), ImageRecoverySchedule::Retry(value) if value == delay));
        }
        assert!(matches!(image_recovery_schedule(origin, budget, 1), ImageRecoverySchedule::Hold));
        assert!(matches!(image_recovery_schedule(origin, u32::MAX, 1), ImageRecoverySchedule::Hold));
    }
    assert!(matches!(image_recovery_schedule(ImageFailureOrigin::StoreConflict, 12, 0), ImageRecoverySchedule::CustodyLost));
    for (base, delay) in [(0, 0), (20_000_000_000, 300_000_000_000), (300_000_000_001, 300_000_000_001), (u128::MAX, u128::MAX)] {
        assert!(matches!(image_recovery_schedule(ImageFailureOrigin::StoreUnavailable, 5, base), ImageRecoverySchedule::Retry(value) if value == delay));
    }
}

#[test]
fn original_quiescence_needs_the_exact_claim_before_the_provider_read() {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_quiescence_claim;
    use cma_sandbox_domain::lease::ActiveOpLease;
    let mut lease = ActiveOpLease::successor(
        None, "update".into(), MajorOpKind::UpdateSandboxImage, "worker".into(), 0,
    ).unwrap();
    assert!(image_quiescence_claim(true, "s", "s", &lease, Some(&lease)));
    assert!(!image_quiescence_claim(false, "s", "s", &lease, Some(&lease)));
    assert!(!image_quiescence_claim(true, "s", "other", &lease, Some(&lease)));
    assert!(!image_quiescence_claim(true, "s", "s", &lease, None));
    let mut later = lease.clone();
    later.lease_until_ms += 1;
    assert!(!image_quiescence_claim(true, "s", "s", &lease, Some(&later)));
    lease.phase = OpExecPhase::FencingRollback;
    assert!(!image_quiescence_claim(true, "s", "s", &lease, Some(&lease)));
}

#[test]
fn original_quiescence_needs_the_same_recovery_operation() {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_quiescence_source;
    assert_eq!(image_quiescence_source::<u64>("op", None), None);
    assert_eq!(image_quiescence_source("op", Some(("other", 17))), None);
    assert_eq!(image_quiescence_source("op", Some(("op", 17))), Some(17));
}

#[test]
fn a_runtime_request_is_terminal_on_either_recorded_outcome() {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_request_terminal;
    assert!(!image_request_terminal(false, false));
    assert!(image_request_terminal(true, false));
    assert!(image_request_terminal(false, true));
    assert!(image_request_terminal(true, true));
}

#[test]
fn native_recovery_requires_the_retained_process_and_parent() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{image_native_source, PublishedBinding, ReopenBinding};
    let binding = PublishedBinding { runtime: "r", generation: Some(1), boot: Some("a"), image: "image", bound_at: "time" };
    let request = || ReopenBinding { runtime: "r", generation: 1, boot: "a" };
    assert!(image_native_source("s", "s", binding, request()));
    assert!(!image_native_source("s", "other", binding, request()));
    assert!(!image_native_source("s", "s", PublishedBinding { boot: None, ..binding }, request()));
    assert!(!image_native_source("s", "s", PublishedBinding { runtime: "other", ..binding }, request()));
    assert!(!image_native_source("s", "s", PublishedBinding { generation: Some(2), ..binding }, request()));
}

#[test]
fn inspection_accepts_only_the_current_running_source_status() {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_native_inspection;
    let read = |observed| image_native_inspection("r", "s", 1, observed);
    assert_eq!(read(None), None);
    assert_eq!(read(Some(("r", "s", 1, true, Some("held")))), Some("held"));
    assert_eq!(read(Some(("r", "s", 1, true, None))), None);
    assert_eq!(read(Some(("r", "s", 1, false, Some("held")))), None);
    assert_eq!(read(Some(("other", "s", 1, true, Some("held")))), None);
    assert_eq!(read(Some(("r", "other", 1, true, Some("held")))), None);
    assert_eq!(read(Some(("r", "s", 2, true, Some("held")))), None);
}

#[test]
fn recovery_keeps_boot_mismatch_ahead_of_restore_pending() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{image_native_status, ImageNativeStatus};
    assert!(matches!(image_native_status("old", "other", true), ImageNativeStatus::WrongBoot));
    assert!(matches!(image_native_status("old", "other", false), ImageNativeStatus::WrongBoot));
    assert!(matches!(image_native_status("old", "old", true), ImageNativeStatus::Restoring));
    assert!(matches!(image_native_status("old", "old", false), ImageNativeStatus::VerifyHome));
}

#[test]
fn recovery_checks_prior_receipt_before_parent_and_boot() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{image_quiescence_path, ImageQuiescencePath};
    for current in [None, Some(false), Some(true)] {
        for boot in [None, Some("boot")] {
            assert!(matches!(image_quiescence_path(true, current, boot), ImageQuiescencePath::Refuse));
        }
    }
    assert!(matches!(image_quiescence_path(false, None, Some("boot")), ImageQuiescencePath::ReadParent));
    assert!(matches!(image_quiescence_path(false, Some(false), Some("boot")), ImageQuiescencePath::Refuse));
    assert!(matches!(image_quiescence_path(false, Some(true), Some("boot")), ImageQuiescencePath::Booted("boot")));
    assert!(matches!(image_quiescence_path::<u64>(false, Some(true), None), ImageQuiescencePath::Nonexecuting));
}

#[test]
fn nonexecuting_recovery_reads_agents_before_the_current_parent() {
    use cma_operation_runner::fenced_timeout::image_update_rules::{image_nonexecuting_verification, ImageNonexecutingStep};
    let gate = |agents, parent| image_nonexecuting_verification(false, true, 0, agents, parent);
    assert!(matches!(gate(None, None), ImageNonexecutingStep::ReadAgents));
    assert!(matches!(gate(Some(0), None), ImageNonexecutingStep::ReadParent));
    assert!(matches!(gate(Some(0), Some(true)), ImageNonexecutingStep::Verify));
    assert!(matches!(gate(Some(0), Some(false)), ImageNonexecutingStep::Refuse));
    assert!(matches!(gate(Some(1), Some(true)), ImageNonexecutingStep::Refuse));
    for (booted, absent, count) in [(true, true, 0), (false, false, 0), (false, true, 1)] {
        assert!(matches!(image_nonexecuting_verification(booted, absent, count, None, None), ImageNonexecutingStep::Refuse));
    }
}
