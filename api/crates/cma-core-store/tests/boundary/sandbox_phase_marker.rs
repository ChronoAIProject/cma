use cma_core_store::sandbox_transactions::operation_phase_rules::{
    marker_admission, marker_awaits_deadline, marker_cause, marker_parks_update,
    marker_readback_scope, marker_receipt, marker_saves_usage, marker_write, parked_failure,
    parked_predecessor, parking_row, retry_admission, sandbox_recorded_cause, FirstRevision,
    MarkerAdmission, MarkerPlan, MarkerReadback, MarkerWrite, Parking, ParkingRow,
    RecordedCauseRefusal, RetryAdmission, RollbackMarker,
};
use cma_operation_runner::fenced_timeout::{Confirmed, RollbackCause};
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};

#[test]
fn a_marker_needs_an_applicable_cause() {
    let applies = |cause: RollbackCause| !matches!(cause, RollbackCause::CreateCredentialExpiry);
    for (cause, applicable, waits) in [
        (RollbackCause::Deadline, true, true),
        (RollbackCause::EffectRefused, true, false),
        (RollbackCause::CreateCredentialExpiry, false, false),
    ] {
        let admission = |phase, awaits_deadline| {
            if applicable {
                MarkerAdmission::Admitted(MarkerPlan {
                    cause,
                    phase,
                    awaits_deadline,
                })
            } else {
                MarkerAdmission::Conflict
            }
        };
        assert_eq!(
            marker_admission(None, Some(cause), applies),
            admission(OpExecPhase::Executing, waits)
        );
        // The recorded cause wins and waits for no clock.
        for named in [None, Some(RollbackCause::EffectRefused)] {
            assert_eq!(
                marker_admission(Some(cause), named, applies),
                admission(OpExecPhase::FencingRollback, false)
            );
        }
        assert_eq!(marker_awaits_deadline(cause), waits);
    }
    assert_eq!(
        marker_admission(None, None, |_| true),
        MarkerAdmission::Superseded
    );
    for kind in [
        MajorOpKind::ProvisionSandbox,
        MajorOpKind::PauseSandbox,
        MajorOpKind::ReviveSandbox,
        MajorOpKind::UpdateSandboxImage,
        MajorOpKind::RetireSandbox,
    ] {
        assert_eq!(
            marker_parks_update(kind),
            kind == MajorOpKind::UpdateSandboxImage,
            "{kind:?}"
        );
    }
}

#[test]
fn a_recorded_marker_is_written_only_to_park_its_request() {
    let update = MajorOpKind::UpdateSandboxImage;
    assert_eq!(
        parking_row(update, Some("row")),
        ParkingRow::Recorded("row")
    );
    assert_eq!(parking_row(update, None::<&str>), ParkingRow::Ready);
    for recorded in [None, Some("row")] {
        assert_eq!(
            parking_row(MajorOpKind::ReviveSandbox, recorded),
            ParkingRow::Unneeded
        );
    }
    for (recorded, parking, write) in [
        (true, Parking::Unneeded, MarkerWrite::Replay),
        (true, Parking::Read(None), MarkerWrite::Replay),
        (
            true,
            Parking::Read(Some("parked")),
            MarkerWrite::Write(Some("parked")),
        ),
        (false, Parking::Unneeded, MarkerWrite::Write(None)),
        (false, Parking::Read(None), MarkerWrite::Write(None)),
        (
            false,
            Parking::Read(Some("parked")),
            MarkerWrite::Write(Some("parked")),
        ),
        (false, Parking::Missing, MarkerWrite::Superseded),
    ] {
        assert_eq!(marker_write(recorded, parking), write, "{recorded}");
    }
}

#[test]
fn a_parked_sandbox_names_its_predecessor_and_failure() {
    assert_eq!(
        parked_predecessor(Some(("parked", 8))),
        Ok(Some(("parked", 7)))
    );
    assert_eq!(parked_predecessor(Some(("parked", 0))), Err(FirstRevision));
    assert_eq!(parked_predecessor(None::<(&str, u64)>), Ok(None));
    assert_eq!(parked_failure(Some(Some("failure"))), Some("failure"));
    assert_eq!(parked_failure(Some(None::<&str>)), None);
    assert_eq!(parked_failure(None::<Option<&str>>), None);
}

#[test]
fn a_written_marker_returns_its_receipt() {
    let marker = RollbackMarker {
        cause: RollbackCause::EffectRefused,
        failure: Some("failure"),
    };
    for (written, cause) in [
        (
            Confirmed::Applied(()),
            Confirmed::Applied(RollbackCause::EffectRefused),
        ),
        (
            Confirmed::Replayed(()),
            Confirmed::Replayed(RollbackCause::EffectRefused),
        ),
        (Confirmed::StaleFence, Confirmed::StaleFence),
        (Confirmed::Superseded, Confirmed::Superseded),
    ] {
        assert_eq!(
            marker_saves_usage(&written, true),
            written == Confirmed::Applied(())
        );
        assert!(!marker_saves_usage(&written, false));
        assert_eq!(marker_cause(marker_receipt(written, marker.clone())), cause);
    }
    assert_eq!(
        marker_readback_scope(marker.clone()),
        MarkerReadback::Exact {
            cause: RollbackCause::EffectRefused,
            failure: "failure"
        }
    );
    let unparked = RollbackMarker {
        failure: None,
        ..marker
    };
    assert_eq!(marker_readback_scope(unparked), MarkerReadback::Phase);
}

#[test]
fn a_retry_ends_at_the_deadline() {
    for (ready, deadline, attempt, admission) in [
        (9, 10, 0, RetryAdmission::Attempt(1)),
        (10, 10, 4, RetryAdmission::Attempt(5)),
        (11, 10, 4, RetryAdmission::PastDeadline),
        (11, 10, u32::MAX, RetryAdmission::PastDeadline),
        (10, 10, u32::MAX, RetryAdmission::Exhausted),
    ] {
        assert_eq!(retry_admission(ready, deadline, attempt), admission);
    }
}

#[test]
fn recorded_cause_keeps_the_exact_decode_result() {
    assert_eq!(
        sandbox_recorded_cause::<u8, &str>(None),
        Err(RecordedCauseRefusal::Missing)
    );
    assert_eq!(
        sandbox_recorded_cause::<u8, &str>(Some(Err("wrong cause"))),
        Err(RecordedCauseRefusal::Malformed("wrong cause"))
    );
    assert_eq!(sandbox_recorded_cause::<u8, &str>(Some(Ok(9))), Ok(9));
}
