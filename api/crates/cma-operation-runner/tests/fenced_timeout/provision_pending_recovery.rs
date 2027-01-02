use cma_operation_runner::fenced_timeout::provision_pending_recovery_rules::{
    provision_pending_lookup, provision_window_admission, AdmissionAction, LiveWindow,
    LookupAction, PendingLookup, PendingRequest, RetainedKey, WindowAdmission,
};

const NOT_NEW: &str = "pending receipt is not a new retained window";
const DIFFERS: &str = "receipt differs from persisted request or coverage";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Receipt(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Fault(u64);

fn request(previous: Option<&'static str>, seconds: u64) -> PendingRequest<'static> {
    PendingRequest {
        request_id: "request",
        quote_id: "quote",
        owner_id: "owner",
        sandbox_id: "sandbox",
        runtime_generation: 4,
        operation_id: "operation",
        previous_window_id: previous,
        seconds,
        running: true,
        cpu_millis: 100,
        memory_mib: 200,
        disk_gib: 3,
    }
}

fn window<'a>(
    receipt: &'a Receipt,
    window_id: &'a str,
    from: u64,
    until: u64,
    generation: u64,
) -> LiveWindow<'a, Receipt> {
    LiveWindow {
        request_id: "request",
        quote_id: "quote",
        window_id,
        owner_id: "owner",
        sandbox_id: "sandbox",
        runtime_generation: generation,
        running: true,
        cpu_millis: 100,
        memory_mib: 200,
        disk_gib: 3,
        covered_from: from,
        covered_until: until,
        receipt,
    }
}

fn recovered<'a>(
    pending: PendingRequest<'a>,
    found: Result<Option<LiveWindow<'a, Receipt>>, &'a Fault>,
) -> PendingLookup<'a, Receipt, Fault> {
    PendingLookup::Recovered { pending, found }
}

fn reserved<'a>(
    pending: PendingRequest<'a>,
    reserved: Result<LiveWindow<'a, Receipt>, &'a Fault>,
) -> PendingLookup<'a, Receipt, Fault> {
    PendingLookup::Reserved { pending, reserved }
}

fn view<'a>(
    request: PendingRequest<'static>,
    receipt: LiveWindow<'a, Receipt>,
    pending: Option<PendingRequest<'static>>,
    current: Option<LiveWindow<'a, Receipt>>,
    retained: &'a [RetainedKey<'static>],
    coverage_start: u64,
) -> WindowAdmission<'a, Receipt> {
    WindowAdmission {
        request,
        receipt,
        pending,
        current,
        retained,
        coverage_start,
    }
}

#[test]
fn lookup_branches_on_absence_error_and_the_returned_window() {
    let pending = request(Some("prior"), 300);
    let other = request(None, 300);
    let body = Receipt(7);
    let other_body = Receipt(8);
    let present = window(&body, "window", 1_000, 1_300, 4);
    let alternate = window(&other_body, "window", 1_000, 1_300, 4);
    let recover_error = Fault(1);
    let reserve_error = Fault(2);

    assert_eq!(
        provision_pending_lookup::<Receipt, Fault>(PendingLookup::NoPending),
        LookupAction::Settled
    );
    assert_eq!(
        provision_pending_lookup(recovered(pending, Err(&recover_error))),
        LookupAction::Failed(&recover_error)
    );
    assert_ne!(
        provision_pending_lookup(recovered(pending, Err(&recover_error))),
        LookupAction::Failed(&reserve_error)
    );
    assert_eq!(
        provision_pending_lookup(recovered(pending, Ok(None))),
        LookupAction::Reserve(pending)
    );
    assert_eq!(
        provision_pending_lookup(recovered(other, Ok(None))),
        LookupAction::Reserve(other)
    );
    assert_ne!(
        provision_pending_lookup(recovered(pending, Ok(None))),
        LookupAction::Reserve(other)
    );
    assert_eq!(
        provision_pending_lookup(recovered(pending, Ok(Some(present)))),
        LookupAction::Admit {
            pending,
            window: present,
        }
    );
    assert_eq!(
        provision_pending_lookup(recovered(pending, Ok(Some(alternate)))),
        LookupAction::Admit {
            pending,
            window: alternate,
        }
    );
    assert_ne!(
        provision_pending_lookup(recovered(pending, Ok(Some(present)))),
        LookupAction::Admit {
            pending,
            window: alternate,
        }
    );
    assert_eq!(
        provision_pending_lookup(reserved(pending, Err(&reserve_error))),
        LookupAction::Failed(&reserve_error)
    );
    assert_eq!(
        provision_pending_lookup(reserved(pending, Ok(present))),
        LookupAction::Admit {
            pending,
            window: present,
        }
    );
}

#[test]
fn admission_checks_the_retained_window_before_the_receipt() {
    let pending = request(Some("prior"), 300);
    let body = Receipt(7);
    let other_body = Receipt(8);
    let good = window(&body, "window", 1_000, 1_300, 4);
    let kept = view(pending, good, Some(pending), None, &[], 40);
    assert_eq!(
        provision_window_admission(kept),
        AdmissionAction::Adopt {
            coverage_start: 1_000,
            receipt: good,
        }
    );
    assert_eq!(
        provision_window_admission(view(
            pending,
            window(&other_body, "window", 1_000, 1_300, 4),
            Some(pending),
            None,
            &[],
            40,
        )),
        AdmissionAction::Adopt {
            coverage_start: 1_000,
            receipt: window(&other_body, "window", 1_000, 1_300, 4),
        }
    );

    let mut mismatched = pending;
    mismatched.quote_id = "other-quote";
    assert_eq!(
        provision_window_admission(view(pending, good, Some(mismatched), None, &[], 40)),
        AdmissionAction::Invalid(NOT_NEW)
    );
    assert_eq!(
        provision_window_admission(view(pending, good, None, None, &[], 40)),
        AdmissionAction::Invalid(NOT_NEW)
    );

    let current = window(&body, "window", 700, 1_000, 4);
    assert_eq!(
        provision_window_admission(view(pending, good, Some(pending), Some(current), &[], 40)),
        AdmissionAction::Invalid(NOT_NEW)
    );
    let adjacent = window(&body, "next", 1_000, 1_300, 4);
    assert_eq!(
        provision_window_admission(view(
            pending,
            adjacent,
            Some(pending),
            Some(current),
            &[],
            40,
        )),
        AdmissionAction::Adopt {
            coverage_start: 40,
            receipt: adjacent,
        }
    );
    let mut renewed = pending;
    renewed.runtime_generation = 5;
    let later_generation = window(&body, "next", 1_500, 1_800, 5);
    assert_eq!(
        provision_window_admission(view(
            renewed,
            later_generation,
            Some(renewed),
            Some(current),
            &[],
            40,
        )),
        AdmissionAction::Adopt {
            coverage_start: 1_500,
            receipt: later_generation,
        }
    );
    let same_edge_new_generation = window(&body, "next", 1_000, 1_300, 5);
    assert_eq!(
        provision_window_admission(view(
            renewed,
            same_edge_new_generation,
            Some(renewed),
            Some(current),
            &[],
            40,
        )),
        AdmissionAction::Adopt {
            coverage_start: 1_000,
            receipt: same_edge_new_generation,
        }
    );

    let request_row = [RetainedKey {
        request_id: "request",
        window_id: "older",
    }];
    assert_eq!(
        provision_window_admission(view(pending, good, Some(pending), None, &request_row, 40)),
        AdmissionAction::Invalid(NOT_NEW)
    );
    let window_row = [
        RetainedKey {
            request_id: "other",
            window_id: "kept",
        },
        RetainedKey {
            request_id: "fresh",
            window_id: "window",
        },
    ];
    assert_eq!(
        provision_window_admission(view(pending, good, Some(pending), None, &window_row, 40)),
        AdmissionAction::Invalid(NOT_NEW)
    );
    let clear_row = [RetainedKey {
        request_id: "other",
        window_id: "kept",
    }];
    assert_eq!(
        provision_window_admission(view(pending, good, Some(pending), None, &clear_row, 40)),
        AdmissionAction::Adopt {
            coverage_start: 1_000,
            receipt: good,
        }
    );
    let empty_ids = [RetainedKey {
        request_id: "other",
        window_id: "",
    }];
    assert_eq!(
        provision_window_admission(view(
            pending,
            window(&body, "", 1_000, 1_300, 4),
            Some(pending),
            None,
            &empty_ids,
            40,
        )),
        AdmissionAction::Invalid(NOT_NEW)
    );

    assert_eq!(
        provision_window_admission(view(
            pending,
            window(&body, "", 1_000, 1_300, 4),
            Some(pending),
            None,
            &[],
            40,
        )),
        AdmissionAction::Invalid(DIFFERS)
    );
    assert_eq!(
        provision_window_admission(view(
            pending,
            window(&body, "window", 1_000, 1_000, 4),
            Some(pending),
            None,
            &[],
            40,
        )),
        AdmissionAction::Invalid(DIFFERS)
    );
    assert_eq!(
        provision_window_admission(view(
            pending,
            window(&body, "window", 1_000, 999, 4),
            Some(pending),
            None,
            &[],
            40,
        )),
        AdmissionAction::Invalid(DIFFERS)
    );
    let mut longer = pending;
    longer.seconds = 299;
    assert_eq!(
        provision_window_admission(view(longer, good, Some(longer), None, &[], 40)),
        AdmissionAction::Invalid(DIFFERS)
    );
    let mut shifted = good;
    shifted.disk_gib = 4;
    assert_eq!(
        provision_window_admission(view(pending, shifted, Some(pending), None, &[], 40)),
        AdmissionAction::Invalid(DIFFERS)
    );
    let mut other_owner = good;
    other_owner.owner_id = "other-owner";
    assert_eq!(
        provision_window_admission(view(pending, other_owner, Some(pending), None, &[], 40)),
        AdmissionAction::Invalid(DIFFERS)
    );
    let gap = window(&body, "next", 1_001, 1_301, 4);
    assert_eq!(
        provision_window_admission(view(pending, gap, Some(pending), Some(current), &[], 40)),
        AdmissionAction::Invalid(DIFFERS)
    );
    let overlap = window(&body, "next", 999, 1_299, 4);
    assert_eq!(
        provision_window_admission(view(
            pending,
            overlap,
            Some(pending),
            Some(current),
            &[],
            40,
        )),
        AdmissionAction::Invalid(DIFFERS)
    );
    let early_generation = window(&body, "next", 999, 1_299, 5);
    assert_eq!(
        provision_window_admission(view(
            renewed,
            early_generation,
            Some(renewed),
            Some(current),
            &[],
            40,
        )),
        AdmissionAction::Invalid(DIFFERS)
    );
    assert_eq!(
        provision_window_admission(view(pending, good, Some(pending), Some(current), &[], 40)),
        AdmissionAction::Invalid(NOT_NEW)
    );
}
