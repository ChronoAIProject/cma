verus! {

pub open spec fn lifecycle_write_rule(matched: u64, result: Result<(), StoreError>) -> bool {
    if matched == 1 {
        result is Ok
    } else {
        result == Err::<(), StoreError>(StoreError::RevisionConflict { expected: 0, actual: 1 })
    }
}

pub open spec fn lifecycle_retry_rule(attempts: u32, delay: i64) -> bool {
    delay == if attempts <= 1 { 5_000int }
        else if attempts == 2 { 10_000int }
        else if attempts == 3 { 20_000int }
        else if attempts == 4 { 40_000int }
        else { 60_000int }
}

pub open spec fn lifecycle_quota_rule(refusals: Option<u32>, retry: Option<QuotaRetry>) -> bool {
    match refusals {
        None => retry == Some(QuotaRetry { delay_ms: 5_000, refusals: 1 }),
        Some(count) => if count == 1 {
            retry == Some(QuotaRetry { delay_ms: 10_000, refusals: 2 })
        } else {
            retry is None
        },
    }
}

pub open spec fn lifecycle_budget_rule(deadline: i64, now: i64, left: u64) -> bool {
    left == if deadline <= now { 0int }
        else if deadline - now >= 600_000 { 600_000int }
        else { deadline - now }
}

pub open spec fn lifecycle_observations_rule(count: usize, fit: bool) -> bool {
    fit == (1 <= count <= 2)
}

pub open spec fn records_progress(event: EventFacts, phase: &str, status: &str) -> bool {
    &&& event.phase@ == phase@
    &&& (event.status@ == status@ || event.status@ == "ready"@)
}

pub open spec fn lifecycle_progress_rule(known: &[EventFacts], phase: &str, status: &str, recorded: bool) -> bool {
    recorded <==> exists |i: int| 0 <= i < known@.len() && records_progress(#[trigger] known@[i], phase, status)
}

pub open spec fn lifecycle_highest_rule(known: &[EventFacts], highest: u64) -> bool {
    &&& forall |i: int| 0 <= i < known@.len() ==> (#[trigger] known@[i]).sequence <= highest
    &&& highest == 0 || exists |i: int| 0 <= i < known@.len() && (#[trigger] known@[i]).sequence == highest
}

pub open spec fn lifecycle_sequence_rule(sequence: u64, next: Option<u64>) -> bool {
    if sequence < i64::MAX {
        next == Some((sequence + 1) as u64)
    } else {
        next is None
    }
}

pub open spec fn lifecycle_claim_release_rule<T>(ending: ClaimEnd<'_, T>, plan: &ClaimRelease<'_, T>) -> bool {
    match ending {
        ClaimEnd::Retry(delay) => {
            &&& plan.status@ == "queued"@
            &&& plan.retry_ms == Some(delay)
            &&& plan.phase is None && plan.connection is None && plan.agent is None && plan.receipt is None
        },
        ClaimEnd::Connection(value) => {
            &&& plan.status@ == "waiting_for_connection"@
            &&& plan.retry_ms == Some(30_000)
            &&& plan.connection == Some(value)
            &&& plan.phase is None && plan.agent is None && plan.receipt is None
        },
        ClaimEnd::Success(agent, receipt) => {
            &&& plan.status@ == "succeeded"@
            &&& plan.phase matches Some(phase) && phase@ == "agent_startup"@
            &&& plan.retry_ms is None && plan.connection is None
            &&& plan.agent matches Some(stored) && stored@ == agent@
            &&& plan.receipt == Some(receipt)
        }
    }
}

pub open spec fn lifecycle_quota_guard_rule(refusals: Option<u32>, guard: &QuotaGuard) -> bool {
    &&& guard.unallocated@[0]@ == "sandbox_id"@
    &&& guard.unallocated@[1]@ == "agent_id"@
    &&& match refusals {
        None => guard.previous is None,
        Some(count) => guard.previous == Some(count as i64),
    }
}

pub open spec fn lifecycle_sandbox_bind_rule(sandbox: &str, guard: &SandboxBindGuard<'_>) -> bool {
    &&& guard.id@ == sandbox@
    &&& guard.refused_type@ == "array"@
    &&& guard.required_absence@ == "canary_admission"@
}

/// The same accepted value, a text by its characters.
pub open spec fn same_pin_value<T>(value: Option<PinValue<'_, T>>, wanted: Option<PinValue<'_, T>>) -> bool {
    match (value, wanted) {
        (None, None) | (Some(PinValue::Absent), Some(PinValue::Absent)) => true,
        (Some(PinValue::Text(text)), Some(PinValue::Text(named))) => text@ == named@,
        (Some(PinValue::Stored(pin)), Some(PinValue::Stored(named))) => pin == named,
        _ => false,
    }
}

/// The field at this path may hold exactly these values.
pub open spec fn pin_field<T>(field: Option<RepositoryField<'_, T>>, path: &str, first: PinValue<'_, T>, second: Option<PinValue<'_, T>>) -> bool {
    match field {
        Some(field) => {
            &&& field.path@ == path@
            &&& same_pin_value(field.values@[0], Some(first))
            &&& same_pin_value(field.values@[1], second)
        },
        None => false,
    }
}

pub open spec fn lifecycle_repository_guard_rule<T>(pin: RepositoryPin<'_, T>, fields: Seq<Option<RepositoryField<'_, T>>>) -> bool {
    &&& fields.len() == 5
    &&& match pin {
        RepositoryPin::Commit(commit) => {
            &&& pin_field(fields[0], "sandbox_id", PinValue::Absent, None)
            &&& pin_field(fields[1], "repository_commit", PinValue::Absent, Some(PinValue::Text(commit)))
            &&& fields[2] is None && fields[3] is None && fields[4] is None
        },
        RepositoryPin::Public(pin) => {
            &&& pin_field(fields[0], "sandbox_id", PinValue::Absent, None)
            &&& pin_field(fields[1], "repository_commit", PinValue::Absent, None)
            &&& pin_field(fields[2], "input.behavior", PinValue::Text("repository_choice"), Some(PinValue::Text("public_repository")))
            &&& pin_field(fields[3], "repository_access_pin", PinValue::Absent, None)
            &&& pin_field(fields[4], "public_repository", PinValue::Absent, Some(PinValue::Stored(pin)))
        },
        RepositoryPin::Access { owner, commit, pin } => {
            &&& pin_field(fields[0], "owner", PinValue::Text(owner), None)
            &&& pin_field(fields[1], "sandbox_id", PinValue::Absent, None)
            &&& pin_field(fields[2], "public_repository", PinValue::Absent, None)
            &&& pin_field(fields[3], "repository_access_pin", PinValue::Absent, Some(PinValue::Stored(pin)))
            &&& pin_field(fields[4], "repository_commit", PinValue::Absent, Some(PinValue::Text(commit)))
        }
    }
}

} // verus!
