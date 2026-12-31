use cma_runtime::admission::Descendants;
use cma_runtime::indexed_authority::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_slot_identity(scope: Scope<'_>) {
    let result = slot_identity(scope);
    let ok = slot_identity(Scope::Slot("agent"));
    let no = slot_identity(Scope::Workspace);
    assert(ok is Some && ok->Some_0@ == "agent"@ && no is None && (result is Some ==> scope is Slot)); // checks slot_identity_rule with indexed_authority_client::check_slot_identity in indexed_authority::indexed_authority_boundaries
}

pub fn check_pending_read(scope: Scope<'_>, descendants: Descendants) {
    let result = pending_read(scope, descendants);
    let ok = pending_read(Scope::Credential, Descendants::Invalidate);
    let no = pending_read(Scope::Credential, Descendants::Preserve);
    assert(ok is Global && no is Skip && (result is Global ==> descendants is Invalidate)); // checks pending_read_rule with indexed_authority_client::check_pending_read in indexed_authority::indexed_authority_boundaries
}

pub fn check_target_read(held: bool, pending: bool, scope: Scope<'_>, descendants: Descendants) {
    let result = target_read(held, pending, scope, descendants);
    let ok = target_read(false, false, Scope::Workspace, Descendants::Invalidate);
    let no = target_read(true, false, Scope::Workspace, Descendants::Invalidate);
    assert(ok is Descendants && no is Hold && (result is Descendants ==> !held && !pending)); // checks target_read_rule with indexed_authority_client::check_target_read in indexed_authority::indexed_authority_boundaries
}

pub fn check_historical_worktree(worktree: Option<&str>, slot: Option<&str>, workspace: Option<&str>) {
    let result = historical_worktree(worktree, slot, workspace);
    let ok = historical_worktree(Some("tree"), Some("agent"), Some("w"));
    let no = historical_worktree(Some("tree"), Some("agent"), None);
    assert(ok && !no && (result && worktree is Some ==> workspace is Some)); // checks historical_worktree_rule with indexed_authority_client::check_historical_worktree in indexed_authority::indexed_authority_boundaries
}

pub fn check_pending_member(member: Option<&str>, target: Option<&str>) {
    let result = pending_member(member, target);
    let ok = pending_member(None, Some("w"));
    let no = pending_member(Some("other"), Some("w"));
    proof { reveal_strlit("other"); reveal_strlit("w"); }
    assert(ok && !no && (!result ==> member is Some && target is Some)); // checks pending_member_rule with indexed_authority_client::check_pending_member in indexed_authority::indexed_authority_boundaries
}

pub fn check_authority_bytes(bytes: usize, budget: usize) {
    let result = authority_bytes(bytes, budget);
    let ok = authority_bytes(65536, 65536);
    let no = authority_bytes(65537, 65536);
    assert(ok && !no && (result ==> bytes <= budget)); // checks authority_bytes_rule with indexed_authority_client::check_authority_bytes in indexed_authority::indexed_authority_boundaries
}

pub fn check_authority_column(column: usize) {
    let result = authority_column(column);
    let ok = authority_column(0);
    let no = authority_column(1);
    assert(ok.0 is Present && ok.1 is None && no.0 is Absent && no.1 == Some(0usize) && (result.0 is Present ==> column == 0)); // checks authority_column_rule with indexed_authority_client::check_authority_column in indexed_authority::indexed_authority_boundaries
}

pub fn check_absence_bounds(first: Option<u64>, last: Option<u64>) {
    let result = absence_bounds(first, last);
    let ok = absence_bounds(Some(4), Some(4));
    let no = absence_bounds(Some(4), None);
    assert(ok && !no && (result && first is Some ==> last is Some && first->Some_0 <= last->Some_0)); // checks absence_bounds_rule with indexed_authority_client::check_absence_bounds in indexed_authority::indexed_authority_boundaries
}

pub fn check_high_water(fences: &[u64], stored: u64) {
    let matching = [4u64, 7];
    let newer = [7u64, 8];
    let result = high_water(fences, stored);
    let ok = high_water(&matching, 7);
    let no = high_water(&newer, 7);
    proof {
        assert(matching@[1] == 7 && newer@[1] == 8);
        assert forall|i: int| 0 <= i < 2 implies #[trigger] matching@[i] <= 7 by {
            assert(i == 0 || i == 1);
        }
    }
    assert(ok && !no && (result ==> fences@.len() > 0)); // checks high_water_rule with indexed_authority_client::check_high_water in indexed_authority::indexed_authority_boundaries
}

pub fn check_creates_authority(records: usize) {
    let result = creates_authority(records);
    let ok = creates_authority(0);
    let no = creates_authority(1);
    assert(ok && !no && (result ==> records == 0)); // checks creates_authority_rule with indexed_authority_client::check_creates_authority in indexed_authority::indexed_authority_boundaries
}

pub fn check_row_lineage(fence: u64, actual: Disposition, expected: Disposition, scope: u64, key: u64) {
    let result = row_lineage(fence, actual, expected, scope, key);
    let ok = row_lineage(7, Disposition::Absent, Disposition::Absent, 11, 11);
    let no = row_lineage(7, Disposition::Absent, Disposition::Absent, 11, 12);
    assert(ok && !no && (result ==> fence != 0 && scope == key)); // checks row_lineage_rule with indexed_authority_client::check_row_lineage in indexed_authority::indexed_authority_boundaries
}

pub fn check_endpoint_replaced(endpoint: Endpoint, disposition: Disposition, current: Option<u64>, candidate: u64) {
    let result = endpoint_replaced(endpoint, disposition, current, candidate);
    let ok = endpoint_replaced(Endpoint::LastAbsent, Disposition::Absent, Some(3), 3);
    let no = endpoint_replaced(Endpoint::FirstAbsent, Disposition::Absent, Some(3), 3);
    assert(ok && !no && (result && endpoint is FirstAbsent && current is Some ==> candidate < current->Some_0)); // checks endpoint_replaced_rule with indexed_authority_client::check_endpoint_replaced in indexed_authority::indexed_authority_boundaries
}

pub fn check_resource_matches(a: Resource<'_>, b: Resource<'_>) {
    let result = resource_matches(a, b);
    let ok = resource_matches(Resource::Process("agent", Some(2)), Resource::Process("agent", Some(2)));
    let no = resource_matches(Resource::Process("agent", Some(2)), Resource::Process("agent", None));
    assert(ok && !no && (result && a is Process ==> b is Process)); // checks resource_matches_rule with indexed_authority_client::check_resource_matches in indexed_authority::indexed_authority_boundaries
}

pub fn check_scope_uses_index(scope: Scope<'_>) {
    let result = scope_uses_index(scope);
    let ok = scope_uses_index(Scope::Slot("agent"));
    let no = scope_uses_index(Scope::Sandbox);
    assert(ok && !no && (result ==> !(scope is Credential))); // checks scope_uses_index_rule with indexed_authority_client::check_scope_uses_index in indexed_authority::indexed_authority_boundaries
}

pub fn check_historical_fence(stored: Option<&[u8]>) {
    let result = historical_fence(stored);
    let ok = historical_fence(None);
    let no = historical_fence(Some(&[]));
    assert(ok == Some(0u64) && no is None && (stored is None ==> result == Some(0u64))); // checks historical_fence_rule with indexed_authority_client::check_historical_fence in indexed_authority::indexed_authority_boundaries
}

}
