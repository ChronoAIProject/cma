verus! {

pub open spec fn budget_seconds_for_kind(kind: MajorOpKind) -> int {
    if kind is Turn {
        5
    } else if kind is ClaimPreparedSandbox || kind is PauseSandbox || kind is RetireSandbox {
        30
    } else if kind is StopAgent || kind is RestartAgent || kind is DeleteAgent {
        45
    } else if kind is StartAgent {
        60
    } else if kind is ProvisionSandbox || kind is UpdateSandboxImage {
        120
    } else if kind is CreateWorkspace || kind is RemoveWorkspace {
        180
    } else {
        480
    }
}

pub open spec fn budget_seconds_result(kind: MajorOpKind, seconds: u64) -> bool {
    seconds as int == budget_seconds_for_kind(kind)
}

pub open spec fn next_fence_result(previous: u64, result: Option<u64>) -> bool {
    match result {
        Some(next) => previous < i64::MAX as u64 && next as int == previous as int + 1,
        None => previous >= i64::MAX as u64,
    }
}

pub open spec fn lease_expiry_result(now_ms: i64, result: Option<i64>) -> bool {
    let expiry = now_ms as int + 5_000;
    match result {
        Some(until) => expiry <= i64::MAX && until as int == expiry,
        None => expiry > i64::MAX,
    }
}

pub open spec fn admission_terms_text(
    previous: Option<(Seq<char>, u64)>,
    op_id: Seq<char>,
    kind: MajorOpKind,
    member: Seq<char>,
    now_ms: i64,
    result: Option<(u64, i64, i64)>,
) -> bool {
    let budget_ms = 1_000 * budget_seconds_for_kind(kind);
    let expiry = now_ms as int + 5_000;
    let deadline = now_ms as int + budget_ms;
    let (same_operation, previous_fence) = match previous {
        Some((id, fence)) => (id == op_id, fence),
        None => (false, 0),
    };
    let can_admit = op_id.len() > 0 && member.len() > 0 && !same_operation
        && previous_fence < i64::MAX as u64 && expiry <= i64::MAX && deadline <= i64::MAX;
    match result {
        Some((fence, until, limit)) =>
            can_admit && fence as int == previous_fence as int + 1
                && until as int == expiry && limit as int == deadline,
        None => !can_admit,
    }
}

pub open spec fn admission_terms_result(
    previous: Option<(&str, u64)>, op_id: &str, kind: MajorOpKind,
    member: &str, now_ms: i64, result: Option<(u64, i64, i64)>,
) -> bool {
    admission_terms_text(match previous {
        Some((id, fence)) => Some((id@, fence)),
        None => None,
    }, op_id@, kind, member@, now_ms, result)
}

pub open spec fn renewed_expiry_result(previous_until_ms: i64, now_ms: i64, result: Option<i64>) -> bool {
    let expiry = now_ms as int + 5_000;
    let can_renew = (now_ms as int) < previous_until_ms && expiry >= previous_until_ms
        && expiry <= i64::MAX;
    match result {
        Some(until) => can_renew && until as int == expiry,
        None => !can_renew,
    }
}

pub open spec fn custody_terms_text(
    owner: Seq<char>,
    replacement: Option<Seq<char>>,
    fence: u64,
    until_ms: i64,
    now_ms: i64,
    result: Option<(u64, i64)>,
) -> bool {
    let eligible = match replacement {
        Some(member) => member.len() > 0 && member != owner,
        None => owner.len() > 0 && now_ms >= until_ms,
    };
    let expiry = now_ms as int + 5_000;
    let can_advance = eligible && fence < i64::MAX as u64 && expiry <= i64::MAX;
    match result {
        Some((next, until)) => can_advance && next as int == fence as int + 1 && until as int == expiry,
        None => !can_advance,
    }
}

pub open spec fn custody_terms_result(
    owner: &str, replacement: Option<&str>, fence: u64, until_ms: i64, now_ms: i64,
    result: Option<(u64, i64)>,
) -> bool {
    custody_terms_text(owner@, match replacement {
        Some(member) => Some(member@),
        None => None,
    }, fence, until_ms, now_ms, result)
}

pub open spec fn same_renewal_result(
    previous_until_ms: i64, until_ms: i64,
    earlier: LeaseIdentity<'_>, current: LeaseIdentity<'_>, result: bool,
) -> bool {
    result == (current.0@ == earlier.0@ && current.1 == earlier.1 && current.2 == earlier.2
        && current.3 == earlier.3 && current.4@ == earlier.4@ && current.5 == earlier.5
        && current.6 == earlier.6 && until_ms >= previous_until_ms)
}

pub open spec fn origin_fence_result(admitted: Option<u64>, current: u64, result: u64) -> bool {
    &&& admitted is None ==> result == current
    &&& admitted is Some ==> result == admitted->Some_0
}

}
