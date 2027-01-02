verus! {

pub const NOT_NEW: &str = "pending receipt is not a new retained window";
pub const DIFFERS: &str = "receipt differs from persisted request or coverage";

pub open spec fn same_previous(left: Option<&str>, right: Option<&str>) -> bool {
    (left is None && right is None)
        || (left matches Some(left_text) && right matches Some(right_text)
            && left_text@ == right_text@)
}

pub open spec fn same_request_spec(saved: PendingRequest<'_>, request: PendingRequest<'_>) -> bool {
    &&& saved.request_id@ == request.request_id@
    &&& saved.quote_id@ == request.quote_id@
    &&& saved.owner_id@ == request.owner_id@
    &&& saved.sandbox_id@ == request.sandbox_id@
    &&& saved.runtime_generation == request.runtime_generation
    &&& saved.operation_id@ == request.operation_id@
    &&& same_previous(saved.previous_window_id, request.previous_window_id)
    &&& saved.seconds == request.seconds
    &&& saved.running == request.running
    &&& saved.cpu_millis == request.cpu_millis
    &&& saved.memory_mib == request.memory_mib
    &&& saved.disk_gib == request.disk_gib
}

pub open spec fn retained_hit(
    rows: Seq<RetainedKey<'_>>,
    index: int,
    request_id: &str,
    window_id: &str,
) -> bool {
    rows[index].request_id@ == request_id@ || rows[index].window_id@ == window_id@
}

pub open spec fn retained_prefix_clear(
    rows: Seq<RetainedKey<'_>>,
    end: int,
    request_id: &str,
    window_id: &str,
) -> bool {
    forall|i: int| 0 <= i < end ==> !retained_hit(rows, i, request_id, window_id)
}

pub open spec fn retained_any(
    rows: Seq<RetainedKey<'_>>,
    request_id: &str,
    window_id: &str,
) -> bool {
    exists|i: int| 0 <= i < rows.len() && #[trigger] retained_hit(rows, i, request_id, window_id)
}

pub open spec fn pending_matches<'a, R>(view: WindowAdmission<'a, R>) -> bool {
    view.pending matches Some(saved) && same_request_spec(saved, view.request)
}

pub open spec fn current_clashes<'a, R>(view: WindowAdmission<'a, R>) -> bool {
    view.current matches Some(window) && window.window_id@ == view.receipt.window_id@
}

pub open spec fn not_new<'a, R>(view: WindowAdmission<'a, R>) -> bool {
    !pending_matches(view)
        || current_clashes(view)
        || retained_any(view.retained@, view.receipt.request_id, view.receipt.window_id)
}

pub open spec fn duration_fits(from: u64, until: u64, seconds: u64) -> bool {
    (until as int) > (from as int)
        && ((until as int) - (from as int)) <= (seconds as int)
}

pub open spec fn identity_fits<'a, R>(
    request: PendingRequest<'a>,
    receipt: LiveWindow<'a, R>,
) -> bool {
    &&& receipt.request_id@ == request.request_id@
    &&& receipt.quote_id@ == request.quote_id@
    &&& receipt.owner_id@ == request.owner_id@
    &&& receipt.sandbox_id@ == request.sandbox_id@
    &&& receipt.runtime_generation == request.runtime_generation
    &&& receipt.running == request.running
    &&& receipt.cpu_millis == request.cpu_millis
    &&& receipt.memory_mib == request.memory_mib
    &&& receipt.disk_gib == request.disk_gib
    &&& receipt.window_id@.len() != 0
}

pub open spec fn follows_previous<'a, R>(
    request: PendingRequest<'a>,
    receipt: LiveWindow<'a, R>,
    previous: Option<LiveWindow<'a, R>>,
) -> bool {
    forall|prior: LiveWindow<'a, R>|
        previous == Some(prior) ==> (
            (receipt.covered_from as int) >= (prior.covered_until as int)
            && (prior.runtime_generation == request.runtime_generation
                ==> receipt.covered_from == prior.covered_until)
        )
}

pub open spec fn receipt_ok_spec<'a, R>(
    request: PendingRequest<'a>,
    receipt: LiveWindow<'a, R>,
    previous: Option<LiveWindow<'a, R>>,
) -> bool {
    identity_fits(request, receipt)
        && duration_fits(receipt.covered_from, receipt.covered_until, request.seconds)
        && follows_previous(request, receipt, previous)
}

pub open spec fn coverage_start_of<'a, R>(view: WindowAdmission<'a, R>) -> u64 {
    match view.current {
        None => view.receipt.covered_from,
        Some(previous) => {
            if previous.runtime_generation != view.receipt.runtime_generation {
                view.receipt.covered_from
            } else {
                view.coverage_start
            }
        },
    }
}

pub open spec fn admission_refusal<'a, R>(view: WindowAdmission<'a, R>) -> AdmissionAction<'a, R> {
    if not_new(view) {
        AdmissionAction::Invalid(NOT_NEW)
    } else {
        AdmissionAction::Invalid(DIFFERS)
    }
}

pub open spec fn adopted<'a, R>(
    view: WindowAdmission<'a, R>,
    coverage_start: u64,
    receipt: LiveWindow<'a, R>,
) -> bool {
    !not_new(view)
        && receipt_ok_spec(view.request, view.receipt, view.current)
        && receipt == view.receipt
        && coverage_start == coverage_start_of(view)
}

pub open spec fn lookup_admits<'a, R, E>(
    observed: PendingLookup<'a, R, E>,
    pending: PendingRequest<'a>,
    window: LiveWindow<'a, R>,
) -> bool {
    (observed matches PendingLookup::Recovered { pending: saved, found: Ok(Some(got)) }
        && saved == pending
        && got == window)
        || (observed matches PendingLookup::Reserved { pending: saved, reserved: Ok(got) }
            && saved == pending
            && got == window)
}

pub open spec fn lookup_rest<'a, R, E>(observed: PendingLookup<'a, R, E>) -> LookupAction<'a, R, E> {
    match observed {
        PendingLookup::NoPending => LookupAction::Settled,
        PendingLookup::Recovered { pending: _, found: Err(error) } => LookupAction::Failed(error),
        PendingLookup::Recovered { pending, found: Ok(None) } => LookupAction::Reserve(pending),
        PendingLookup::Recovered { pending, found: Ok(Some(window)) } => {
            LookupAction::Admit { pending, window }
        },
        PendingLookup::Reserved { pending: _, reserved: Err(error) } => LookupAction::Failed(error),
        PendingLookup::Reserved { pending, reserved: Ok(window) } => {
            LookupAction::Admit { pending, window }
        },
    }
}

pub open spec fn provision_pending_lookup_result<'a, R, E>(
    observed: PendingLookup<'a, R, E>,
    action: LookupAction<'a, R, E>,
) -> bool {
    &&& ((!(exists|pending: PendingRequest<'a>, window: LiveWindow<'a, R>|
            #[trigger] lookup_admits(observed, pending, window)))
        ==> action == lookup_rest(observed))
    &&& ((forall|pending: PendingRequest<'a>, window: LiveWindow<'a, R>|
        (action == (LookupAction::Admit { pending, window })
            && lookup_admits(observed, pending, window))
        <==> lookup_admits(observed, pending, window)))
}

pub open spec fn provision_window_admission_result<'a, R>(
    view: WindowAdmission<'a, R>,
    action: AdmissionAction<'a, R>,
) -> bool {
    &&& ((!(exists|coverage_start: u64, receipt: LiveWindow<'a, R>|
            #[trigger] adopted(view, coverage_start, receipt)))
        ==> action == admission_refusal(view))
    &&& ((forall|coverage_start: u64, receipt: LiveWindow<'a, R>|
        (action == (AdmissionAction::Adopt { coverage_start, receipt })
            && adopted(view, coverage_start, receipt))
        <==> adopted(view, coverage_start, receipt)))
}

}
