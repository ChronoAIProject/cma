use cma_operation_runner::agent_ownership::coordinator_lifecycle::{
    late_grant_read_needed, retain_custody_error, Lifecycle, LifecyclePort, LifecycleSignals,
};
use cma_operation_runner::agent_ownership::heartbeat_diagnostics::{
    heartbeat_cancelled, heartbeat_diagnostic_millis, heartbeat_outcome,
};
use cma_operation_runner::agent_ownership::renewal_diagnostics::{
    renewal_log_plan, RenewalLogEvent,
};
use cma_operation_runner::agent_ownership::HeartbeatError;
use cma_sandbox_domain::ownership::OwnershipError;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::{sync::watch, time::Instant};

struct RecordingPort<'a> {
    signals: &'a LifecycleSignals<'a>,
    contain: bool,
    admitted: bool,
    started: Instant,
    calls: Mutex<Vec<(&'static str, Lifecycle, bool)>>,
    owner: Arc<u8>,
}

impl RecordingPort<'_> {
    fn record(&self, name: &'static str, member_lock_held: bool) {
        assert_eq!(
            self.signals.member_deadline.try_lock().is_err(),
            member_lock_held
        );
        self.calls.lock().unwrap().push((
            name,
            *self.signals.lifecycle.borrow(),
            *self.signals.failed.borrow(),
        ));
    }
}

impl LifecyclePort for RecordingPort<'_> {
    type Authority = u8;

    fn withdraw_membership(&self) {
        self.record("withdraw", true);
    }

    fn contains_failures(&self) -> bool {
        assert!(self.signals.member_deadline.try_lock().is_ok());
        self.contain
    }

    async fn prepare_drain(&self, until: Instant) -> Result<(), OwnershipError> {
        assert_eq!(until, self.started + Duration::from_secs(23));
        self.record("prepare", false);
        if self.admitted {
            Ok(())
        } else {
            Err(OwnershipError::Unavailable(
                "drain admission refused".into(),
            ))
        }
    }

    async fn owned(&self) -> Vec<Arc<u8>> {
        self.record("owned", false);
        vec![Arc::clone(&self.owner)]
    }

    fn revoke_authority(&self, authority: &u8, reason: &'static str) {
        assert_eq!(*authority, 42);
        self.record(reason, false);
    }

    fn revoke_retained(&self, reason: &'static str) {
        self.record(reason, false);
    }
}

#[tokio::test(start_paused = true)]
async fn drain_and_failure_preserve_watch_and_revocation_order() {
    for (initial, contain) in [(Lifecycle::Serving, false), (Lifecycle::Failed, true)] {
        let started = Instant::now();
        let deadline = Mutex::new(started);
        let draining = AtomicBool::new(false);
        let (failed, _) = watch::channel(initial == Lifecycle::Failed);
        let (lifecycle, mut observer) = watch::channel(initial);
        let signals = LifecycleSignals {
            member_deadline: &deadline,
            draining: &draining,
            failed: &failed,
            lifecycle: &lifecycle,
        };
        let port = RecordingPort {
            signals: &signals,
            contain,
            admitted: false,
            started,
            calls: Mutex::new(Vec::new()),
            owner: Arc::new(42),
        };
        signals.stop_admission(&port);
        assert!(draining.load(Ordering::Acquire));
        assert_eq!(
            observer.has_changed().unwrap(),
            initial == Lifecycle::Serving
        );
        let mut expected = vec![("withdraw", initial, initial == Lifecycle::Failed)];
        if contain {
            expected.push(("manager_drain", Lifecycle::Failed, true));
        }
        assert_eq!(*port.calls.lock().unwrap(), expected);
        observer.borrow_and_update();
        signals.stop_admission(&port);
        assert!(!observer.has_changed().unwrap());
    }

    for admitted in [true, false] {
        let started = Instant::now();
        let deadline = Mutex::new(started);
        let draining = AtomicBool::new(false);
        let (failed, _) = watch::channel(false);
        let (lifecycle, _) = watch::channel(Lifecycle::Serving);
        let signals = LifecycleSignals {
            member_deadline: &deadline,
            draining: &draining,
            failed: &failed,
            lifecycle: &lifecycle,
        };
        let port = RecordingPort {
            signals: &signals,
            contain: true,
            admitted,
            started,
            calls: Mutex::new(Vec::new()),
            owner: Arc::new(42),
        };
        let result = signals.begin_drain(&port).await;
        assert!(Arc::ptr_eq(&result[0], &port.owner));
        let mut expected = vec![("prepare", Lifecycle::Serving, false)];
        let phase = if admitted {
            Lifecycle::Serving
        } else {
            expected.extend([
                ("withdraw", Lifecycle::Failed, true),
                ("manager_failure", Lifecycle::Failed, true),
            ]);
            Lifecycle::Failed
        };
        expected.extend([
            ("owned", phase, !admitted),
            ("manager_drain", phase, !admitted),
        ]);
        assert_eq!(*port.calls.lock().unwrap(), expected);
    }
}

#[test]
fn custody_keeps_late_grants_and_error_priority() {
    use cma_operation_runner::agent_ownership::coordinator_lifecycle::{
        acquisition_finish, acquisition_finish_mode, AcquisitionFinish, AcquisitionFinishMode,
    };

    assert!(!late_grant_read_needed(false, &None::<u8>));
    assert!(late_grant_read_needed(true, &None::<u8>));
    assert!(!late_grant_read_needed(true, &Some(7u8)));

    let timeout = OwnershipError::Unavailable("first attempt timed out".into());
    let later_timeout = OwnershipError::Unavailable("second attempt timed out".into());
    assert_eq!(
        retain_custody_error(Some(timeout.clone()), later_timeout),
        timeout,
    );
    let invalid = OwnershipError::Invalid("exact write outcome was mismatched".into());
    assert_eq!(
        retain_custody_error(Some(timeout), invalid.clone()),
        invalid,
    );
    assert_eq!(
        retain_custody_error(Some(invalid.clone()), OwnershipError::Stale),
        invalid,
    );
    assert_eq!(
        retain_custody_error(None, OwnershipError::IncompatibleProtocol),
        OwnershipError::IncompatibleProtocol,
    );

    let poll = acquisition_finish_mode(true);
    let drain = acquisition_finish_mode(false);
    assert!(matches!(poll, AcquisitionFinishMode::Poll));
    assert!(matches!(drain, AcquisitionFinishMode::Drain));
    assert!(matches!(
        acquisition_finish::<u8>(poll, true, None),
        AcquisitionFinish::Complete,
    ));
    assert!(matches!(
        acquisition_finish::<u8>(drain, false, None),
        AcquisitionFinish::Complete,
    ));
    assert!(matches!(
        acquisition_finish::<u8>(drain, true, None),
        AcquisitionFinish::Unresolved,
    ));
    assert!(matches!(
        acquisition_finish(drain, true, Some("exact first error")),
        AcquisitionFinish::Failed("exact first error"),
    ));
}

#[test]
fn durable_drain_keeps_registration_and_heartbeat_order() {
    use cma_operation_runner::agent_ownership::coordinator_lifecycle::{
        drain_membership, drain_registration, drain_uses_maintenance_lock, DrainMembership,
        DrainRegistration,
    };
    use cma_operation_runner::agent_ownership::MaintenancePolicy;

    let unregistered = Some("pending registration");
    let registered: Option<&str> = None;
    assert!(matches!(
        drain_registration::<&str>(false, None),
        DrainRegistration::WaitForActivation,
    ));
    assert!(matches!(
        drain_registration(false, Some(&unregistered)),
        DrainRegistration::CompleteUnregistered,
    ));
    assert!(matches!(
        drain_registration(false, Some(&registered)),
        DrainRegistration::Continue,
    ));
    assert!(matches!(
        drain_registration::<&str>(true, None),
        DrainRegistration::Continue,
    ));
    assert!(drain_uses_maintenance_lock(MaintenancePolicy::Legacy));
    assert!(!drain_uses_maintenance_lock(MaintenancePolicy::ContainFailures));
    assert!(matches!(
        drain_membership(Ok(7)),
        DrainMembership::Confirm(7),
    ));
    assert!(matches!(
        drain_membership::<u8>(Err(OwnershipError::Unavailable("lost reply".into()))),
        DrainMembership::ReadMembership,
    ));
    assert!(matches!(
        drain_membership::<u8>(Err(OwnershipError::Stale)),
        DrainMembership::Refuse(OwnershipError::Stale),
    ));
}

#[test]
fn heartbeat_diagnostics_preserve_original_outcomes() {
    use HeartbeatError::{Deadline, Store};
    use OwnershipError::{IncompatibleProtocol, Invalid, Stale, Unavailable};

    assert_eq!(heartbeat_diagnostic_millis(0), 0);
    assert_eq!(heartbeat_diagnostic_millis(u64::MAX as u128), u64::MAX);
    assert_eq!(heartbeat_diagnostic_millis((u64::MAX as u128) + 1), 0);
    assert_eq!(heartbeat_diagnostic_millis(u128::MAX), u64::MAX);

    for (error, code, expected) in [
        (None, Some(50), None),
        (Some(Deadline), Some(50), Some("server_deadline")),
        (Some(Deadline), Some(49), Some("deadline")),
        (Some(Deadline), None, Some("deadline")),
        (
            Some(Store(Unavailable("lost reply".into()))),
            Some(50),
            Some("store_unavailable"),
        ),
        (Some(Store(Stale)), None, Some("stale")),
        (
            Some(Store(IncompatibleProtocol)),
            None,
            Some("incompatible"),
        ),
        (
            Some(Store(Invalid("invalid row".into()))),
            None,
            Some("invalid"),
        ),
    ] {
        assert_eq!(heartbeat_outcome(error.as_ref(), code), expected);
    }

    assert_eq!(heartbeat_cancelled(true), None);
    assert_eq!(heartbeat_cancelled(false), Some("caller_cancelled"));
    assert_eq!(
        Deadline.to_string(),
        "ownership operation exceeded its deadline"
    );
    assert_eq!(
        Deadline.into_ownership_error(),
        Unavailable("ownership operation exceeded its deadline".into()),
    );
}

#[test]
fn renewal_diagnostics_keep_completion_and_drop_distinct() {
    use RenewalLogEvent::{Completed, Dropped};
    for (event, timing, warning) in [
        (Completed(None), Some("completed"), None),
        (
            Completed(Some("transaction_deadline")),
            Some("transaction_deadline"),
            Some("transaction_deadline"),
        ),
        (Dropped { finished: true }, None, None),
        (
            Dropped { finished: false },
            Some("caller_cancelled"),
            Some("caller_cancelled"),
        ),
    ] {
        let plan = renewal_log_plan(event);
        assert_eq!((plan.timing, plan.warning), (timing, warning));
    }
}
