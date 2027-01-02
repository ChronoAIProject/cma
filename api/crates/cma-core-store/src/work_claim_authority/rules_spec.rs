verus! {

pub open spec fn ordinary_ledger_guard_rule(guard: LedgerMaintenanceGuard) -> bool {
    &&& guard.field@ == "ledger_maintenance"@
    &&& guard.operator@ == "$exists"@
    &&& !guard.exists
}

pub open spec fn held_work_fence_rule(holder: &str, fence: u64, result: Option<i64>) -> bool {
    &&& (result is Some <==> holder@.len() != 0 && 0 < fence <= i64::MAX as u64)
    &&& (result matches Some(stored) ==> stored as int == fence as int)
}

pub open spec fn acquisition_deadline_rule(until: Option<i64>, result: AcquisitionDeadline) -> bool {
    &&& (result is Due <==> until is None)
    &&& (result matches AcquisitionDeadline::Future(deadline) ==> until == Some(deadline))
}

/// One stored value as an aggregation expression reads it.
pub enum StoredValue {
    Missing,
    Null,
    /// The deprecated BSON type. `$ifNull` replaces it, `$type` does not call it missing.
    Undefined,
    /// An Int32 or an Int64.
    Integer(int),
    /// A double or a decimal with a whole value.
    WholeNumber(int),
    Text(Seq<char>),
    /// A document. Two documents have the same number exactly when `$eq` finds them equal.
    Object(int),
    /// Every other value, a fraction and an array included, numbered in the same way.
    Other(int),
}

pub open spec fn whole_number(value: StoredValue) -> Option<int> {
    match value {
        StoredValue::Integer(number) => Some(number),
        StoredValue::WholeNumber(number) => Some(number),
        _ => None,
    }
}

/// The answer of `$eq` for two different empty values, one of them undefined. The model does not decide it.
pub open spec fn empty_values_agree(left: StoredValue, right: StoredValue) -> bool {
    is_nullish(left) && is_nullish(right) && (left is Undefined || right is Undefined)
        && arbitrary::<spec_fn(StoredValue, StoredValue) -> bool>()(left, right)
}

/// What `$eq` answers. The type of a number does not count.
pub open spec fn same_value(left: StoredValue, right: StoredValue) -> bool {
    match (whole_number(left), whole_number(right)) {
        (Some(left), Some(right)) => left == right,
        _ => left == right || empty_values_agree(left, right),
    }
}

/// The order of MongoDB between two values that the model does not decide.
pub open spec fn sorts_after(left: StoredValue, right: StoredValue) -> bool {
    arbitrary::<spec_fn(StoredValue, StoredValue) -> bool>()(left, right)
}

/// What `$gt` answers against a whole number. Missing and null sort below every number, texts and documents above.
pub open spec fn above(value: StoredValue, bound: int) -> bool {
    match value {
        StoredValue::Missing | StoredValue::Null => false,
        StoredValue::Integer(number) => number > bound,
        StoredValue::WholeNumber(number) => number > bound,
        StoredValue::Text(_) | StoredValue::Object(_) => true,
        StoredValue::Undefined | StoredValue::Other(_) => sorts_after(value, StoredValue::Integer(bound)),
    }
}

/// What `$gte` answers.
pub open spec fn at_least(left: StoredValue, right: StoredValue) -> bool {
    match (whole_number(left), whole_number(right)) {
        (Some(left), Some(right)) => left >= right,
        (Some(left), None) => !above(right, left),
        (None, Some(right)) => above(left, right),
        (None, None) => left == right || sorts_after(left, right),
    }
}

/// The values that `$ifNull` replaces.
pub open spec fn is_nullish(value: StoredValue) -> bool {
    value is Missing || value is Null || value is Undefined
}

/// What `$ifNull` answers. A value of the wrong type stays.
pub open spec fn or_default(value: StoredValue, default: StoredValue) -> StoredValue {
    if is_nullish(value) { default } else { value }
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
