verus! {

pub open spec fn held_work_fence_rule(holder: &str, fence: u64, result: Option<i64>) -> bool {
    &&& (result is Some <==> holder@.len() != 0 && 0 < fence <= i64::MAX as u64)
    &&& (result matches Some(stored) ==> stored as int == fence as int)
}

pub open spec fn acquisition_deadline_rule(until: Option<i64>, result: AcquisitionDeadline) -> bool {
    &&& (result is Due <==> until is None)
    &&& (result matches AcquisitionDeadline::Future(deadline) ==> until == Some(deadline))
}

/// How MongoDB decides the test. `None` is a value that has no time.
pub open spec fn server_time_passes(test: ServerTimeTest, at: Option<int>, now: int) -> bool {
    (at is Some || !test.refuse_unreadable) && if test.operator@ == "$lte"@ {
        at matches Some(at) ==> at <= now
    } else if test.operator@ == "$gt"@ {
        at matches Some(at) && at > now
    } else {
        arbitrary()
    }
}

/// The wanted state of a stored time. Without a time it is neither due nor held.
pub open spec fn time_is(wanted: StoredTime, at: Option<int>, now: int) -> bool {
    at matches Some(at) && match wanted {
        StoredTime::Due => at < now + 1,
        StoredTime::Held => now + 1 <= at,
    }
}

pub open spec fn server_time_rule(wanted: StoredTime, test: ServerTimeTest) -> bool {
    forall |at: Option<int>, now: int| #[trigger] server_time_passes(test, at, now) <==> time_is(wanted, at, now)
}

/// The times of one row: its due time, the BSON type of its lease expiry and that expiry.
pub struct StoredWork {
    pub ready: Option<int>,
    pub lease_type: Seq<char>,
    pub lease: Option<int>,
}

pub open spec fn work_available(plan: AvailabilityPlan, row: StoredWork, now: int) -> bool {
    time_is(plan.ready, row.ready, now) && (
        row.lease_type == plan.free_lease_types@[0]@
        || row.lease_type == plan.free_lease_types@[1]@
        || time_is(plan.ended_lease, row.lease, now)
    )
}

pub open spec fn availability_rule(plan: AvailabilityPlan) -> bool {
    forall |row: StoredWork, now: int| #[trigger] work_available(plan, row, now) <==> (
        (row.ready matches Some(ready) && ready <= now) && (
            row.lease_type == "missing"@ || row.lease_type == "null"@
            || (row.lease matches Some(ended) && ended <= now)
        )
    )
}

/// Both stored copies of a lease expiry.
pub struct StoredExpiry {
    pub column: Option<Seq<char>>,
    pub aggregate: Option<Seq<char>>,
}

pub open spec fn expiry_copy(row: StoredExpiry, path: Seq<char>) -> Option<Seq<char>> {
    if path == "$work_lease_expires_at"@ {
        row.column
    } else if path == "$record.work.lease.expires_at"@ {
        row.aggregate
    } else {
        arbitrary()
    }
}

/// `convert` is the date conversion of the server. It gives no time for a text that is not a date.
pub open spec fn expiry_held(
    plan: HeldExpiryPlan, row: StoredExpiry, convert: spec_fn(Option<Seq<char>>) -> Option<int>, now: int,
) -> bool {
    expiry_copy(row, plan.read@) == expiry_copy(row, plan.copy@)
        && time_is(plan.expiry, convert(expiry_copy(row, plan.read@)), now)
}

pub open spec fn held_expiry_rule(plan: HeldExpiryPlan) -> bool {
    forall |row: StoredExpiry, convert: spec_fn(Option<Seq<char>>) -> Option<int>, now: int|
        #[trigger] expiry_held(plan, row, convert, now) <==> (
            row.column == row.aggregate && (convert(row.column) matches Some(until) && until > now)
        )
}
}
