verus! {

pub open spec fn lifecycle_takeover_claim_rule(fence: i64, token: &str, expected: &str, names: bool) -> bool {
    names == (fence > 0 && token@ == expected@)
}

pub open spec fn lifecycle_held_rule(
    named: Option<(&str, i64)>, same_token: bool, stored: Option<(&str, i64)>, held: bool,
) -> bool {
    held <==> {
        &&& same_token
        &&& named is Some
        &&& stored is Some
        &&& stored->Some_0.0@ == named->Some_0.0@
        &&& stored->Some_0.1 == named->Some_0.1
    }
}

pub open spec fn lifecycle_sealed_rule(matched: u64, sealed: bool) -> bool {
    sealed == (matched == 1)
}

pub open spec fn lifecycle_scope_rule(connection_wait: bool, scope: ClaimScope) -> bool {
    (scope is Connection) == connection_wait
}

pub open spec fn lifecycle_holders_rule(holders: usize, left: bool) -> bool {
    left == (holders > 0)
}

pub open spec fn lifecycle_takeover_rule(holder: &str, successor: &str, fence: i64, allowed: bool) -> bool {
    allowed == (holder@ != successor@ && fence < i64::MAX)
}

pub open spec fn lifecycle_outcome_rule(claimed: bool, outcome: &'static str) -> bool {
    outcome@ == if claimed { "applied"@ } else { "superseded"@ }
}

pub open spec fn lifecycle_member_rule(bytes: usize, named: bool) -> bool {
    named == (bytes > 0)
}

pub open spec fn lifecycle_fence_rule(fence: Option<i64>, source: FenceSource) -> bool {
    source == match fence {
        Some(fence) => FenceSource::Exact(fence),
        None => FenceSource::Imported,
    }
}

pub open spec fn lifecycle_version_rule(version: i64, current: bool) -> bool {
    current == (version == 1)
}

pub open spec fn lifecycle_request_rule(saved: &str, requested: &str, same: bool) -> bool {
    same == (saved@ == requested@)
}

pub open spec fn lifecycle_winner_rule<R>(found: Option<R>, answer: Result<R, NotVisible>) -> bool {
    match found {
        Some(winner) => answer == Ok::<R, NotVisible>(winner),
        None => answer is Err,
    }
}

/// A stored time. Only a single date can be compared with the clock.
pub enum StoredTime {
    Missing,
    Null,
    At(int),
    Array,
}

/// The fields of a stored operation that a scan reads.
pub ghost struct StoredOperation {
    pub status: Seq<char>,
    /// The time that is stored under this name.
    pub time: spec_fn(Seq<char>) -> StoredTime,
}

pub open spec fn is_due(time: StoredTime, now: int) -> bool {
    match time {
        StoredTime::Missing | StoredTime::Null => true,
        StoredTime::At(at) => at <= now,
        StoredTime::Array => false,
    }
}

pub open spec fn status_selected(test: StatusTest, status: Seq<char>) -> bool {
    match test {
        StatusTest::Is(name) => status == name@,
        StatusTest::OneOf(one, other) => status == one@ || status == other@,
    }
}

/// What the terms of a scan select.
pub open spec fn scope_selected(terms: (ScopeTerm, Option<ScopeTerm>), row: StoredOperation, now: int) -> bool {
    ||| status_selected(terms.0.status, row.status) && is_due((row.time)(terms.0.due@), now)
    ||| terms.1 matches Some(other) && status_selected(other.status, row.status) && is_due((row.time)(other.due@), now)
}

pub open spec fn claimable(scope: ClaimScope, row: StoredOperation, now: int) -> bool {
    let retry = is_due((row.time)("retry_at"@), now);
    match scope {
        ClaimScope::Connection => row.status == "waiting_for_connection"@ && retry,
        ClaimScope::Work => {
            ||| row.status == "queued"@ && retry
            ||| (row.status == "running"@ || row.status == "ready"@) && is_due((row.time)("lease_expires_at"@), now)
        },
    }
}

pub open spec fn lifecycle_terms_rule(scope: ClaimScope, terms: (ScopeTerm, Option<ScopeTerm>)) -> bool {
    forall |row: StoredOperation, now: int| #[trigger] scope_selected(terms, row, now) <==> claimable(scope, row, now)
}

/// What the test selects, by the type names and the operator that the server knows.
pub open spec fn due_selected(test: DueTest, time: StoredTime, now: int) -> bool {
    let unset = |name: Seq<char>| name == test.unset.0@ || name == test.unset.1@;
    let compared = |name: Seq<char>| name == test.time@ && test.compare@ == "$lte"@ && test.clock@ == "$$NOW"@;
    match time {
        StoredTime::Missing => unset("missing"@),
        StoredTime::Null => unset("null"@),
        StoredTime::At(at) => unset("date"@) || compared("date"@) && at <= now,
        StoredTime::Array => unset("array"@) || compared("array"@),
    }
}

pub open spec fn lifecycle_due_rule(test: DueTest) -> bool {
    forall |time: StoredTime, now: int| #[trigger] due_selected(test, time, now) <==> is_due(time, now)
}

pub open spec fn lifecycle_held_status_rule(status: &str, held: bool) -> bool {
    held <==> status@ == "running"@ || status@ == "ready"@
}

pub open spec fn lifecycle_lost_rule(
    found: &FoundClaim<'_>, live: Seq<String>, buckets: Seq<u16>, include_unsharded: bool, lost: bool,
) -> bool {
    lost <==> {
        &&& found.schema_version == 1
        &&& found.status@ == "running"@ || found.status@ == "ready"@
        &&& found.member_bound
        &&& found.holder is Some
        &&& forall |i: int| 0 <= i < live.len() ==> (#[trigger] live[i])@ != found.holder->Some_0@
        &&& match found.shard { Some(shard) => buckets.contains(shard), None => include_unsharded }
    }
}

pub open spec fn lifecycle_guard_rule(read: ReadClaim<'_>, guard: Option<ClaimGuard<'_>>) -> bool {
    match guard {
        None => read.status@ != "running"@ && read.status@ != "ready"@,
        Some(guard) => {
            &&& read.status@ == "running"@ || read.status@ == "ready"@
            &&& guard.claim == read && guard.member_bound
        },
    }
}

/// The three fields that an observed claim is compared by.
pub ghost struct StoredSnapshot<L> {
    pub status: Seq<char>,
    pub claim: Option<L>,
    pub token: Option<Seq<char>>,
}

pub open spec fn snapshot_of<L>(status: &str, claim: Option<L>, token: Option<&str>) -> StoredSnapshot<L> {
    StoredSnapshot { status: status@, claim, token: match token { Some(token) => Some(token@), None => None } }
}

pub open spec fn snapshot_selected<L>(guard: SnapshotGuard<'_, L>, row: StoredSnapshot<L>) -> bool {
    row == snapshot_of(guard.status, guard.claim, guard.token)
}

pub open spec fn lifecycle_snapshot_rule<L>(status: &str, claim: Option<L>, token: Option<&str>, guard: SnapshotGuard<'_, L>) -> bool {
    forall |row: StoredSnapshot<L>| #[trigger] snapshot_selected(guard, row) <==> row == snapshot_of(status, claim, token)
}

/// The counters of a stored operation by the name that the server reads. A missing one is `None`.
pub ghost struct StoredCounters {
    pub count: spec_fn(Seq<char>) -> Option<int>,
}

pub open spec fn counted(counter: Option<int>, missing: int) -> int {
    match counter { Some(count) => count, None => missing }
}

pub open spec fn larger(one: int, other: int) -> int {
    if one >= other { one } else { other }
}

/// The attempts and the fence after this step. Nothing but the step itself says how they are counted.
pub open spec fn stepped(step: ClaimStep, row: StoredCounters) -> (int, int) {
    let stored = |name: &'static str| counted((row.count)(name@), step.missing as int);
    let prior = match step.prior {
        PriorFence::Exact(fence) => fence as int,
        PriorFence::LargerOf(one, other) => larger(stored(one), stored(other)),
    };
    (stored(step.attempts) + step.attempts_by, prior + step.fence_by)
}

pub open spec fn lifecycle_step_rule(source: FenceSource, step: ClaimStep) -> bool {
    &&& step.status@ == "running"@
    &&& forall |row: StoredCounters| (#[trigger] stepped(step, row)) == (counted((row.count)("$attempts"@), 0) + 1, match source {
        FenceSource::Exact(fence) => fence + 1,
        FenceSource::Imported => larger(counted((row.count)("$op_lease.op_fence"@), 0), counted((row.count)("$attempts"@), 0)) + 1,
    })
}

} // verus!
