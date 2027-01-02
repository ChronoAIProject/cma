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
