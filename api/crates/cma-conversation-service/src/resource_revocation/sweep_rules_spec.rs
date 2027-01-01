verus! {

pub open spec fn sweep_scan_rule(
    discovering: bool, queued: usize, active: usize, limit: usize, time: Ordering, result: ScanPlan,
) -> bool {
    let available = !discovering && queued == 0 && active < limit;
    match result {
        ScanPlan::Start => available && time !is Less,
        ScanPlan::WakeAtScan => available && time is Less,
        ScanPlan::Wait => !available,
    }
}

pub open spec fn sweep_slot_rule(active: usize, limit: usize, result: bool) -> bool {
    result <==> active < limit
}

pub open spec fn sweep_guard_rule(active: usize, held: bool, result: ReconciliationGuard) -> bool {
    match result {
        ReconciliationGuard::Release => active == 0,
        ReconciliationGuard::Acquire => active > 0 && !held,
        ReconciliationGuard::Keep => active > 0 && held,
    }
}

pub open spec fn sweep_accept_page_rule<Deadline>(phase: &SweepPhase<Deadline>, result: bool) -> bool {
    result <==> *phase is Open
}

pub open spec fn sweep_discovery_output_rule<Page, Progress, Error>(
    output: Option<ChildOutput<Result<Page, Error>, Progress>>, unknown: Error,
    result: Result<Page, Error>,
) -> bool {
    match output {
        Some(ChildOutput::Discovery(original)) => result == original,
        _ => result == Err(unknown),
    }
}

pub open spec fn sweep_reconciliation_output_rule<Page, Progress, Error>(
    output: Option<ChildOutput<Page, Result<Progress, Error>>>, unknown: Error,
    result: Result<Progress, Error>,
) -> bool {
    match output {
        Some(ChildOutput::Reconciliation(original)) => result == original,
        _ => result == Err(unknown),
    }
}

pub open spec fn sweep_status_rule(
    signalled: bool, connected: bool, active: usize, limit: usize, discovery: bool, result: SweepStatus,
) -> bool {
    let open = !signalled && connected;
    match result {
        SweepStatus::Shutdown => !open,
        SweepStatus::Slots => open && active >= limit,
        SweepStatus::Discovering => open && active < limit && discovery,
        SweepStatus::Idle => open && active < limit && !discovery,
    }
}

pub open spec fn sweep_drain_rule<Deadline>(phase: SweepPhase<Deadline>, result: DrainPlan<Deadline>) -> bool {
    match result {
        DrainPlan::Begin => phase is Open,
        DrainPlan::WaitBeforeDeadline(deadline) => phase == SweepPhase::Draining(deadline),
        DrainPlan::JoinAborted => phase is Aborted,
        DrainPlan::AlreadyClosed => phase is Closed,
    }
}

pub open spec fn sweep_discovery_outcome_rule(count: usize, result: SweepOutcome) -> bool {
    (result is Idle && count == 0) || (result is Effective && count > 0)
}

pub open spec fn sweep_failure_outcome_rule(unknown: bool, result: SweepOutcome) -> bool {
    (result is Unknown && unknown) || (result is Error && !unknown)
}

pub open spec fn sweep_claim_rule<Id>(
    active: usize, limit: usize, operation: Id, inserted: bool, result: Option<Id>,
) -> bool {
    match result {
        Some(selected) => selected == operation && active < limit && inserted,
        None => active >= limit || !inserted,
    }
}

pub open spec fn sweep_unclaimed_rule(active: Seq<&str>, operation: &str, absent: bool) -> bool {
    absent <==> (forall |i: int| 0 <= i < active.len() ==> (#[trigger] active[i])@ != operation@)
}

pub open spec fn sweep_discovery_mask_rule(page: Seq<&str>, active: Seq<&str>, selected: Seq<bool>) -> bool {
    selected.len() == page.len()
        && (forall |i: int| 0 <= i < page.len() ==> sweep_unclaimed_rule(active, page[i], #[trigger] selected[i]))
}

}
