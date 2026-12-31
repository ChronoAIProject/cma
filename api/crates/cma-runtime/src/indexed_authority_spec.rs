use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn slot_identity_rule(scope: Scope<'_>, result: Option<&str>) -> bool {
    match scope {
        Scope::Slot(slot) => result is Some && result->Some_0@ == slot@,
        _ => result is None,
    }
}

pub open spec fn pending_read_rule(scope: Scope<'_>, descendants: Descendants, result: PendingRead) -> bool {
    let global = scope is Sandbox || scope is Credential;
    &&& (result is Target <==> !global)
    &&& (result is Global <==> global && descendants is Invalidate)
    &&& (result is Skip <==> global && !(descendants is Invalidate))
}

pub open spec fn target_read_rule(held: bool, pending: bool, scope: Scope<'_>, descendants: Descendants, result: TargetRead) -> bool {
    let scan = scope is Workspace && descendants is Invalidate;
    &&& (result is Hold <==> held || pending)
    &&& (result is Descendants <==> !held && !pending && scan)
    &&& (result is Clear <==> !held && !pending && !scan)
}

pub open spec fn historical_worktree_rule(worktree: Option<&str>, slot: Option<&str>, workspace: Option<&str>, result: bool) -> bool {
    result <==> (worktree is Some ==> slot is Some && workspace is Some)
}

pub open spec fn pending_member_rule(member: Option<&str>, target: Option<&str>, result: bool) -> bool {
    !result <==> (member is Some && target is Some && member->Some_0@ != target->Some_0@)
}

pub open spec fn authority_bytes_rule(bytes: usize, budget: usize, result: bool) -> bool {
    result <==> budget as int - bytes >= 0
}

pub open spec fn authority_column_rule(column: usize, result: (Disposition, Option<usize>)) -> bool {
    &&& (result.0 is Present <==> column == 0)
    &&& (result.1 is None <==> column == 0)
    &&& (result.1 == Some(0usize) <==> column == 1)
    &&& (result.1 == Some(1usize) <==> column >= 2)
}

pub open spec fn absence_bounds_rule(first: Option<u64>, last: Option<u64>, result: bool) -> bool {
    result <==> ((first is Some <==> last is Some) && (first is Some ==> first->Some_0 <= last->Some_0))
}

pub open spec fn high_water_rule(fences: &[u64], stored: u64, result: bool) -> bool {
    result <==> ((exists|i: int| 0 <= i < fences@.len() && #[trigger] fences@[i] == stored)
        && (forall|i: int| 0 <= i < fences@.len() ==> #[trigger] fences@[i] <= stored))
}

pub open spec fn creates_authority_rule(records: usize, result: bool) -> bool {
    !result <==> records > 0
}

pub open spec fn row_lineage_rule(fence: u64, observed: Disposition, expected: Disposition, scope: u64, stored_scope: u64, result: bool) -> bool {
    result <==> (fence > 0 && (observed, scope) == (expected, stored_scope))
}

pub open spec fn endpoint_replaced_rule(endpoint: Endpoint, disposition: Disposition, current: Option<u64>, candidate: u64, result: bool) -> bool {
    let correct_column = (endpoint is LatestPresent) == (disposition is Present);
    let first = (endpoint is FirstAbsent) && (current is Some ==> candidate < current->Some_0);
    let latest = !(endpoint is FirstAbsent) && (current is Some ==> candidate >= current->Some_0);
    result <==> (correct_column && (first || latest))
}

pub open spec fn resource_identity(resource: Resource<'_>) -> (int, Seq<char>, Option<Seq<char>>, Option<u64>) {
    match resource {
        Resource::Worktree(workspace, name) => (0, workspace@, Some(name@), None),
        Resource::Home(slot) => (1, slot@, None, None),
        Resource::Skill(slot, skill) => (2, slot@, Some(skill@), None),
        Resource::Process(slot, incarnation) => (3, slot@, None, incarnation),
    }
}

pub open spec fn resource_matches_rule(a: Resource<'_>, b: Resource<'_>, result: bool) -> bool {
    result <==> resource_identity(a) == resource_identity(b)
}


pub open spec fn scope_uses_index_rule(scope: Scope<'_>, result: bool) -> bool {
    !result <==> (scope is Sandbox || scope is Credential)
}

pub open spec fn historical_fence_rule(high: Option<&[u8]>, result: Option<u64>) -> bool {
    &&& (result == Some(0u64) <==> high is None)
    &&& (high is Some ==> crate::enforcement::fence_decoding_rule(high->Some_0@, result))
}

}
