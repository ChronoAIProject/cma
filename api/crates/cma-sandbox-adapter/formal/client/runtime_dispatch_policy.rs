use cma_sandbox_adapter::runtime_dispatch_policy::*;
use vstd::prelude::*;
use vstd::std_specs::iter::IteratorSpec;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_pre_dispatch_list(row_count: usize, cursor: Option<&str>, version: Option<&str>) {
    let observed = pre_dispatch_list(row_count, cursor, version);
    let ghost incomplete = row_count != 0 || (cursor is Some && cursor->Some_0@.len() > 0);
    assert(match observed { // checks pre_dispatch_list_rule with check_pre_dispatch_list in runtime_dispatch::dispatch_inventory_preserves_original_precedence
        PreDispatchList::Conflict => incomplete,
        PreDispatchList::VersionMissing => !incomplete
            && (version is None || version->Some_0@.len() == 0),
        PreDispatchList::Observed(value) => !incomplete && version is Some
            && value@.len() != 0 && value@ == version->Some_0@,
    });
    proof { reveal_strlit("cursor"); reveal_strlit("7"); reveal_strlit(""); }
    let occupied = pre_dispatch_list(1, None, None);
    let paged = pre_dispatch_list(0, Some("cursor"), Some("7"));
    let version_missing = pre_dispatch_list(0, Some(""), None);
    let clean = pre_dispatch_list(0, Some(""), Some("7"));
    assert(occupied is Conflict && paged is Conflict && version_missing is VersionMissing);
    assert(match clean {
        PreDispatchList::Observed(value) => value@ == "7"@,
        _ => false,
    });
}

pub fn check_dispatch_marker(observed: &str, operation: &str, requested: Option<&str>) {
    let accepted = dispatch_marker_matches(observed, operation, requested);
    assert(!accepted == (observed@ != operation@ || requested is None // checks dispatch_marker_matches_rule with check_dispatch_marker in runtime_dispatch::dispatch_marker_binds_original_operation_and_request
        || requested->Some_0@ != observed@));
    proof { reveal_strlit("original"); reveal_strlit("different"); }
    let exact = dispatch_marker_matches("original", "original", Some("original"));
    let foreign = dispatch_marker_matches("original", "different", Some("different"));
    let missing = dispatch_marker_matches("original", "original", None);
    assert(exact && !foreign && !missing);
}


pub fn check_allocation_name(
    rows: usize,
    cursor: Option<&str>,
    uid: Option<&str>,
    original: &str,
) {
    let disposition = allocation_name_observation(rows, cursor, uid, original);
    let ghost complete = rows <= 1 && (cursor is None || cursor->Some_0@.len() == 0);
    assert({ // checks allocation_name_rule with check_allocation_name in runtime_dispatch::allocation_name_preserves_complete_list_and_uid_order
        &&& (disposition is Incomplete) == !complete
        &&& (disposition is Absent) == (complete && rows == 0)
        &&& (disposition is OriginalPresent) ==
            (complete && rows == 1 && uid is Some && uid->Some_0@ == original@)
        &&& (disposition is Replaced) ==
            (complete && rows == 1 && (uid is None || uid->Some_0@ != original@))
    });
    proof { reveal_strlit("old"); reveal_strlit("new"); reveal_strlit("page"); reveal_strlit(""); }
    let original = allocation_name_observation(1, Some(""), Some("old"), "old");
    let missing = allocation_name_observation(1, None, None, "old");
    let rebound = allocation_name_observation(1, None, Some("new"), "old");
    let next_page = allocation_name_observation(1, Some("page"), Some("old"), "old");
    let empty = allocation_name_observation(0, None, None, "old");
    assert(original is OriginalPresent && missing is Replaced && rebound is Replaced);
    assert(next_page is Incomplete && empty is Absent);
}

pub fn check_owned_pod_count(seen: usize, page: usize) {
    let total = owned_pod_count(seen, page);
    assert({ // checks owned_pod_count_rule with check_owned_pod_count in runtime_dispatch::owned_pod_inventory_accepts_exact_limit
        &&& (total is None) == (seen as int + page as int >= 10_001)
        &&& (total is Some) ==> total->Some_0 >= seen
            && total->Some_0 - seen == page && total->Some_0 <= 10_000
    });
    let at_limit = owned_pod_count(9_999, 1);
    let too_many = owned_pod_count(10_000, 1);
    let impossible_page = owned_pod_count(1, usize::MAX);
    assert(at_limit == Some(10_000usize) && too_many is None && impossible_page is None);
}


pub fn check_pod_list_version(previous: Option<&str>, observed: Option<&str>) {
    let result = pod_list_version(previous, observed);
    let ghost has_version = observed is Some && observed->Some_0@.len() > 0;
    let ghost coherent = previous is None || previous->Some_0@ == observed->Some_0@;
    assert({ // checks pod_list_version_rule with check_pod_list_version in runtime_dispatch::pod_list_rejects_empty_and_changed_version
        &&& (result is Missing) == !has_version
        &&& (result is Changed) == (has_version && !coherent)
        &&& match result {
            PodListVersion::Accepted(value) => has_version && coherent && value@ == observed->Some_0@,
            _ => !has_version || !coherent,
        }
    });
    proof { reveal_strlit("old"); reveal_strlit("new"); reveal_strlit(""); }
    let missing = pod_list_version(Some("old"), Some(""));
    let changed = pod_list_version(Some("old"), Some("new"));
    let first = pod_list_version(None, Some("new"));
    let retained = pod_list_version(Some("old"), Some("old"));
    assert(missing is Missing && changed is Changed && first is Accepted && retained is Accepted);
}

pub fn check_runtime_delete_list(
    rows: usize, cursor: Option<&str>, uid: Option<&str>, original: &str, version: Option<&str>,
) {
    let result = runtime_delete_list(rows, cursor, uid, original, version);
    let ghost complete = rows <= 1 && (cursor is None || cursor->Some_0@.len() == 0);
    let ghost same_uid = rows == 1 && uid is Some && uid->Some_0@ == original@;
    let ghost has_version = version is Some && version->Some_0@.len() > 0;
    assert({ // checks runtime_delete_list_rule with check_runtime_delete_list in runtime_dispatch::post_delete_read_preserves_distinct_outcomes
        &&& (result is Incomplete) == !complete
        &&& (result is OriginalPresent) == (complete && same_uid)
        &&& (result is VersionMissing) == (complete && !same_uid && !has_version)
        &&& match result {
            RuntimeDeleteList::ObservePods(value) =>
                complete && !same_uid && has_version && value@ == version->Some_0@,
            _ => !complete || same_uid || !has_version,
        }
    });
    proof { reveal_strlit("old"); reveal_strlit("new"); reveal_strlit("4"); }
    let original = runtime_delete_list(1, None, Some("old"), "old", None);
    let rebound = runtime_delete_list(1, None, Some("new"), "old", Some("4"));
    let missing = runtime_delete_list(1, None, None, "old", None);
    let incomplete = runtime_delete_list(2, None, Some("old"), "old", None);
    assert(original is OriginalPresent && rebound is ObservePods);
    assert(missing is VersionMissing && incomplete is Incomplete);
}


pub fn check_original_pod_owner(original: &str, first: &str, middle: &str, last: &str) {
    let found = contains_original_pod_owner([first, middle, last].into_iter(), original);
    proof { reveal_strlit("prior"); reveal_strlit("other"); }
    let late = contains_original_pod_owner(["other", "prior"].into_iter(), "prior");
    let early = contains_original_pod_owner(["prior", "other"].into_iter(), "prior");
    let none = contains_original_pod_owner(["other", "other"].into_iter(), "prior");
    let empty = contains_original_pod_owner([].into_iter(), "prior");
    assert((found == (first@ == original@ || middle@ == original@ || last@ == original@)) // checks owned_pod_uid_rule with check_original_pod_owner in runtime_dispatch::late_original_pod_owner_keeps_the_allocation_live
        && late && early && !none && !empty);
}


pub fn check_allocation_scope(
    configured: Option<&str>, recorded: &str, actual: &str, expected: &str, handle: &str, name: &str,
) {
    let allowed = allocation_scope_matches(configured, recorded, (actual, expected), handle, name);
    assert(allowed == (configured is Some && configured->Some_0@ == recorded@ && actual@ == expected@ // checks allocation_scope_rule with check_allocation_scope in runtime_dispatch::allocation_scope_checks_original_coordinates_and_selector
        && handle@ == name@ && name.spec_bytes().len() <= 253
        && forall|i: int| 0 <= i < name.spec_bytes().len() ==> {
            let value = #[trigger] name.spec_bytes()[i];
            (value >= 97 && value <= 122) || (value >= 48 && value <= 57)
                || value == 45 || value == 46
        }));
    let missing = allocation_scope_matches(None, recorded, (actual, actual), handle, name);
    assert(!missing);
}


pub fn check_bound_runtime_incarnation(
    actual: RetainedIncarnation<'_>, expected: RetainedIncarnation<'_>,
) {
    let ghost left = actual;
    let ghost right = expected;
    let same = bound_runtime_incarnation_matches(actual, expected);
    assert((left.scope@ != right.scope@ || left.namespace@ != right.namespace@ // checks bound_runtime_incarnation_rule with check_bound_runtime_incarnation in runtime_dispatch::bound_runtime_matches_all_original_incarnation_fields
        || left.name@ != right.name@ || left.uid@ != right.uid@
        || left.generation != right.generation || left.identity_digest@ != right.identity_digest@)
        == !same);
}

pub fn check_dispatch_metadata<'a, I: Iterator<Item = (&'a str, Option<&'a str>)>>(observed: I)
    requires observed.obeys_prophetic_iter_laws(),
{
    let ghost rows = observed.remaining();
    let allowed = dispatch_metadata_matches(observed);
    assert(!allowed == (exists|i: int| 0 <= i < rows.len() && { // checks dispatch_metadata_rule with check_dispatch_metadata in runtime_dispatch::dispatch_metadata_requires_every_exact_value
        let row = #[trigger] rows[i];
        row.1 is None || row.1->Some_0@ != row.0@
    }));
    let matches = dispatch_metadata_matches(vec![("first", Some("first"))].into_iter());
    let missing = dispatch_metadata_matches(vec![("first", Some("first")), ("second", None)].into_iter());
    assert(matches && !missing);
}

pub fn check_allocation_absence_version(version: &str) {
    let allowed = allocation_absence_version_allowed(version);
    assert(!allowed == (version@ == "0"@ // checks allocation_absence_version_rule with check_allocation_absence_version in runtime_dispatch::strict_allocation_absence_requires_a_nonzero_identifier
        || !cma_runtime_wire::provider_finality::provider_finality_identifier_rule(version@)));
    let zero = allocation_absence_version_allowed("0");
    assert(!zero);
}

}
