verus! {

pub open spec fn parent_result(p: ParentSnapshot<'_>, result: bool) -> bool {
    let blocked = p.create_owns_workspace || p.archive_pending || p.capturing
        || p.status is Rotating || p.status is Reviving || (p.deferred && !p.bootstrap_ready);
    result == (p.parent_owner@ == p.workspace_owner@ && !blocked)
}

pub open spec fn memory_claim_kind_result(
    expected_matches: bool, parent: ParentSnapshot<'_>, schedule: WorkSchedule<'_>, now: &str,
    result: Option<MajorOpKind>,
) -> bool {
    let eligible = expected_matches && parent_result(parent, true) && due_result(schedule, now, true);
    &&& (result is Some <==> eligible)
    &&& (result is Some ==> (result->Some_0 is CreateWorkspace && schedule.status is Preparing)
        || (result->Some_0 is RemoveWorkspace && schedule.status is Removing))
}

pub open spec fn binding_result(present: bool, projection: Option<bool>, result: Option<bool>) -> bool {
    (result is None <==> !present)
        && (result == Some(true) <==> present && projection == Some(true))
        && (result == Some(false) <==> present && projection != Some(true))
}

pub open spec fn applied_result(selected: u64, returned: Option<u64>, result: bool) -> bool {
    result == (returned == Some(selected))
}

pub open spec fn grant_result<E>(commit: Commit<E>, result: Grant<E>) -> bool {
    (result is Granted <==> commit is Committed)
        && (result is Declined <==> commit is Retry)
        && match commit {
            Commit::Failed(error) | Commit::Unknown(error) => result == Grant::Unavailable(error),
            _ => true,
        }
}

pub open spec fn page_result(limit: u16, maximum: u16, scope: &cma_sandbox_domain::placement::WorkScope<'_>,
    cursor_revision: Option<u64>, protocol: u32, result: Page) -> bool {
    let valid = 1 <= limit <= maximum && (cursor_revision is None || cursor_revision == Some(scope.placement_revision));
    let current = scope.protocol == protocol;
    (result is Invalid <==> !valid)
        && (result is Conflict <==> valid && !current)
        && (result is Empty <==> valid && current && scope.buckets@.len() == 0)
        && (result is Read <==> valid && current && scope.buckets@.len() > 0)
}

pub open spec fn continuation_result(len: usize, limit: u16, result: bool) -> bool {
    result == (limit > 0 && len as int == limit as int)
}

pub open spec fn live_result(
    content_matches: bool,
    status: WorkspaceStatus,
    ordinary_expiry: Option<i64>,
    ordinary_holder: &str,
    lease: &ActiveOpLease,
    now: i64,
    result: bool,
) -> bool {
    let numbered = cma_sandbox_domain::lease::lease_facts(lease);
    let wrong_operation = match status {
        WorkspaceStatus::Preparing => !(numbered.1 is CreateWorkspace),
        WorkspaceStatus::Removing => !(numbered.1 is RemoveWorkspace),
        _ => true,
    };
    let expired = (match ordinary_expiry {
        Some(expiry) => expiry <= now,
        None => true,
    }) || numbered.5 <= now;
    result == (content_matches && !expired && !wrong_operation && ordinary_holder@ == numbered.4)
}

pub open spec fn authority_result(current: &ActiveOpLease, supplied: &ActiveOpLease, effect_origin: u64, result: bool) -> bool {
    use cma_sandbox_domain::lease::{lease_facts, lease_origin_rule};
    let c = lease_facts(current);
    let s = lease_facts(supplied);
    let current_key = (c.0, c.1, c.2, c.4, c.6, c.7);
    let supplied_key = (s.0, s.1, s.2, s.4, s.6, s.7);
    result == (current_key == supplied_key
        && lease_origin_rule(current, effect_origin)
        && lease_origin_rule(supplied, effect_origin))
}

pub open spec fn observed_custody_eligible(
    lease: &ActiveOpLease, kind: MajorOpKind, custody: ObservedCustody,
) -> bool {
    let facts = cma_sandbox_domain::lease::lease_facts(lease);
    facts.1 == kind && match custody {
        ObservedCustody::Memory | ObservedCustody::Mongo { binding_matches: Some(true), .. } => true,
        ObservedCustody::Mongo { binding_matches: Some(false), .. } => false,
        ObservedCustody::Mongo { binding_matches: None, origin_key_present } =>
            facts.4 == "workspace-admission"@ && facts.7 is Executing && !origin_key_present
                && facts.6 as int == facts.5 as int +
                    1_000 * cma_sandbox_domain::lease::budget_seconds_for_kind(kind),
    }
}

pub open spec fn observed_action_result(
    lease: &ActiveOpLease, kind: MajorOpKind, custody: ObservedCustody,
    request: &ClaimRequest, result: Action,
) -> bool {
    let facts = cma_sandbox_domain::lease::lease_facts(lease);
    let eligible = observed_custody_eligible(lease, kind, custody);
    let expired = facts.5 <= request.now_ms;
    let same = facts.4 == request.holder@;
    let resume = eligible && !expired && same && custody is Memory;
    &&& (result is Resume <==> resume)
    &&& (result is Reacquire <==> eligible && expired && same)
    &&& (result is Transfer <==> eligible && expired && !same)
    &&& (result is Decline <==> !eligible || (!expired && !resume))
}

pub open spec fn creation_result(snapshot: CreationSnapshot<'_>, request: ClaimRequest, result: LeasePlan) -> bool {
    use cma_sandbox_domain::lease::{lease_successor_rule, lease_reacquire_rule, lease_takeover_rule};
    let replaced = match result { LeasePlan::Replace(lease) => Some(lease), _ => None };
    &&& !(result is Restart)
    &&& match snapshot {
        CreationSnapshot::First { operation_id } =>
            !(result is Decline || result is Resume)
                && lease_successor_rule(None, operation_id@, MajorOpKind::CreateWorkspace, request.holder@, request.now_ms, replaced),
        CreationSnapshot::Existing { lease, custody } => {
            let observed = cma_sandbox_domain::lease::lease_facts(lease);
            let same = observed.4 == request.holder@;
            let expired = observed.5 <= request.now_ms;
            let eligible = observed_custody_eligible(lease, MajorOpKind::CreateWorkspace, custody);
            let can_resume = !expired && same && custody is Memory;
            &&& (result is Decline <==> !eligible || (!expired && !can_resume))
            &&& (result is Resume <==> eligible && can_resume)
            &&& eligible && expired ==> if same {
                lease_reacquire_rule(lease, request.now_ms, replaced)
            } else {
                lease_takeover_rule(lease, request.holder@, request.now_ms, replaced)
            }
        },
    }
}


pub open spec fn removal_result(snapshot: RemovalSnapshot<'_>, request: ClaimRequest, result: LeasePlan) -> bool {
    use cma_sandbox_domain::lease::{lease_successor_rule, lease_reacquire_rule, lease_takeover_rule};
    let lease = snapshot.lease;
    let observed = cma_sandbox_domain::lease::lease_facts(lease);
    let same = observed.4 == request.holder@;
    let expired = observed.5 <= request.now_ms;
    let eligible = snapshot.workspace_status is Removing
        && observed_custody_eligible(lease, MajorOpKind::RemoveWorkspace, snapshot.custody);
    let resume = eligible && !expired && same && snapshot.custody is Memory;
    let start_new_attempt = eligible && expired && !snapshot.target_present && snapshot.valid_removal
        && observed.6 <= request.now_ms
        && !lease_successor_rule(Some(lease), snapshot.successor_id@, MajorOpKind::RemoveWorkspace,
            request.holder@, request.now_ms, None);
    let replaced = match result { LeasePlan::Replace(lease) => Some(lease), _ => None };
    &&& (result is Decline <==> !eligible || (!expired && !resume))
    &&& (result is Resume <==> resume)
    &&& (result is Restart <==> start_new_attempt)
    &&& match result {
        LeasePlan::Restart(restarted) => lease_successor_rule(Some(lease), snapshot.successor_id@,
            MajorOpKind::RemoveWorkspace, request.holder@, request.now_ms, Some(restarted)),
        _ => true,
    }
    &&& eligible && expired && !start_new_attempt ==> if same {
        lease_reacquire_rule(lease, request.now_ms, replaced)
    } else {
        lease_takeover_rule(lease, request.holder@, request.now_ms, replaced)
    }
}

pub open spec fn expiry_choice_result(requested: &[u8], numbered: &[u8], result: bool) -> bool {
    result == lexically_before(numbered@, requested@)
}

pub open spec fn lexically_before(left: Seq<u8>, right: Seq<u8>) -> bool {
    let common = if left.len() <= right.len() { left.len() } else { right.len() };
    ||| exists|i: int| 0 <= i < common && #[trigger] left[i] < right[i]
        && forall|j: int| 0 <= j < i ==> #[trigger] left[j] == right[j]
    ||| left.len() < right.len() && forall|j: int| 0 <= j < common ==> #[trigger] left[j] == right[j]
}

pub open spec fn revision_result(previous: u64, result: Option<u64>) -> bool {
    (result is None <==> previous == u64::MAX)
        && (result is Some ==> result->Some_0 as int == previous as int + 1)
}

pub open spec fn committed_revision_follows_result(previous: u64, committed: u64, result: bool) -> bool {
    result == (committed as int == previous as int + 1)
}

pub open spec fn publication_parent_result(actual: PublicationParent<'_>, supplied: PublicationParent<'_>, result: bool) -> bool {
    use cma_sandbox_domain::lease::lease_facts;
    let actual_lease = match actual.lease { Some(lease) => Some(lease_facts(lease)), None => None };
    let supplied_lease = match supplied.lease { Some(lease) => Some(lease_facts(lease)), None => None };
    result == ((actual.revision, actual.status, actual.key_generation, actual_lease)
        == (supplied.revision, supplied.status, supplied.key_generation, supplied_lease))
}

pub open spec fn publication_target_result(pinned: Option<PublicationTarget<'_>>, current: PublicationTarget<'_>, result: bool) -> bool {
    result == match pinned {
        Some(pin) => (pin.runtime@, pin.generation, pin.boot@, pin.home@)
            == (current.runtime@, current.generation, current.boot@, current.home@),
        None => false,
    }
}

pub open spec fn numbered_binding_result(work_fence: u64, lease: &ActiveOpLease, result: NumberedBinding) -> bool {
    result.work_fence == work_fence
        && result.write_fence == cma_sandbox_domain::lease::lease_facts(lease).2
        && cma_sandbox_domain::lease::lease_origin_rule(lease, result.origin)
}

pub open spec fn expiry_result(requested: String, numbered: String, result: String) -> bool {
    use vstd::utf8::encode_utf8;
    result@ == if lexically_before(encode_utf8(numbered@), encode_utf8(requested@)) {
        numbered@
    } else {
        requested@
    }
}

pub open spec fn paired_result(
    lease: &ActiveOpLease,
    work_fence: u64,
    requested: String,
    numbered_expiry: String,
    result: PairedWrite<'_>,
) -> bool {
    result.numbered == lease
        && numbered_binding_result(work_fence, lease, result.binding)
        && expiry_result(requested, numbered_expiry, result.ordinary_expiry)
}

pub open spec fn due_result(schedule: WorkSchedule<'_>, now: &str, result: bool) -> bool {
    use vstd::utf8::encode_utf8;
    let due = |stamp: &str| !lexically_before(encode_utf8(now@), encode_utf8(stamp@));
    let runnable = schedule.status is Preparing || schedule.status is Removing;
    result == (runnable && due(schedule.ready_at) && match schedule.lease_until {
        Some(until) => due(until),
        None => true,
    })
}

pub open spec fn ordinary_result(fence: u64, holder: &str, now: &str, until: &str, result: OrdinaryWrite) -> bool {
    use vstd::utf8::encode_utf8;
    let valid = cma_runtime_wire::nonblank_text_rule(holder@, true) && lexically_before(encode_utf8(now@), encode_utf8(until@));
    (result is InvalidLease <==> !valid)
        && (result is Exhausted <==> valid && fence == u64::MAX)
        && match result {
            OrdinaryWrite::Install { fence: current, next_fence } =>
                current == fence && next_fence as int == fence as int + 1,
            _ => true,
        }
}

}
