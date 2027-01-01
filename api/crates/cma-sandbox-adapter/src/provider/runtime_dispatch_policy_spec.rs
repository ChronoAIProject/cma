use vstd::string::StringSliceAdditionalSpecFns;
use vstd::std_specs::iter::IteratorSpec;

verus! {

pub open spec fn pre_dispatch_list_rule(
    row_count: usize,
    cursor: Option<&str>,
    version: Option<&str>,
    result: PreDispatchList,
) -> bool {
    let incomplete = row_count > 0 || (cursor is Some && cursor->Some_0@.len() > 0);
    if incomplete {
        result is Conflict
    } else if version is None || version->Some_0@.len() == 0 {
        result is VersionMissing
    } else {
        match result {
            PreDispatchList::Observed(value) => value@ == version->Some_0@,
            _ => false,
        }
    }
}

pub open spec fn dispatch_marker_matches_rule(
    observed: &str,
    operation: &str,
    requested: Option<&str>,
    accepted: bool,
) -> bool {
    accepted == (requested is Some && requested->Some_0@ == operation@ && observed@ == operation@)
}


pub open spec fn allocation_name_rule(
    row_count: usize,
    cursor: Option<&str>,
    first_uid: Option<&str>,
    original_uid: &str,
    result: AllocationNameObservation,
) -> bool {
    if row_count > 1 || (cursor is Some && cursor->Some_0@.len() != 0) {
        result is Incomplete
    } else if row_count == 0 {
        result is Absent
    } else if first_uid is Some && first_uid->Some_0@ == original_uid@ {
        result is OriginalPresent
    } else {
        result is Replaced
    }
}

pub open spec fn owned_pod_count_rule(seen: usize, page: usize, total: Option<usize>) -> bool {
    let observed = seen as int + page as int;
    if observed <= 10_000 {
        total is Some && total->Some_0 as int == observed
    } else {
        total is None
    }
}


pub open spec fn pod_list_version_rule(
    previous: Option<&str>,
    observed: Option<&str>,
    result: PodListVersion,
) -> bool {
    if observed is None || observed->Some_0@.len() == 0 {
        result is Missing
    } else if previous is Some && previous->Some_0@ != observed->Some_0@ {
        result is Changed
    } else {
        match result {
            PodListVersion::Accepted(version) => version@ == observed->Some_0@,
            _ => false,
        }
    }
}

pub open spec fn runtime_delete_list_rule(
    row_count: usize,
    cursor: Option<&str>,
    first_uid: Option<&str>,
    original_uid: &str,
    version: Option<&str>,
    result: RuntimeDeleteList,
) -> bool {
    if row_count > 1 || (cursor is Some && cursor->Some_0@.len() != 0) {
        result is Incomplete
    } else if row_count == 1 && first_uid is Some && first_uid->Some_0@ == original_uid@ {
        result is OriginalPresent
    } else if version is None || version->Some_0@.len() == 0 {
        result is VersionMissing
    } else {
        match result {
            RuntimeDeleteList::ObservePods(value) => value@ == version->Some_0@,
            _ => false,
        }
    }
}


#[verifier::prophetic]
pub open spec fn owned_pod_uid_rule<'a, I: Iterator<Item = &'a str>>(
    owners: I,
    original_uid: &str,
    found: bool,
) -> bool {
    let rows = owners.remaining();
    found <==> exists|index: int| 0 <= index < rows.len()
        && (#[trigger] rows[index])@ == original_uid@
}


pub open spec fn provider_selector_byte(byte: u8) -> bool {
    97 <= byte <= 122 || 48 <= byte <= 57 || byte == 45 || byte == 46
}

pub open spec fn allocation_scope_rule(
    configured_scope: Option<&str>,
    recorded_scope: &str,
    namespaces: (&str, &str),
    handle: &str,
    name: &str,
    allowed: bool,
) -> bool {
    let bytes = name.spec_bytes();
    allowed == (configured_scope is Some && configured_scope->Some_0@ == recorded_scope@
        && namespaces.0@ == namespaces.1@ && handle@ == name@ && bytes.len() <= 253
        && forall|i: int| 0 <= i < bytes.len() ==> provider_selector_byte(#[trigger] bytes[i]))
}


pub open spec fn bound_runtime_incarnation_rule(
    actual: RetainedIncarnation,
    expected: RetainedIncarnation,
    same: bool,
) -> bool {
    same == ((
        actual.scope@, actual.namespace@, actual.name@, actual.uid@,
        actual.generation, actual.identity_digest@,
    ) == (
        expected.scope@, expected.namespace@, expected.name@, expected.uid@,
        expected.generation, expected.identity_digest@,
    ))
}

#[verifier::prophetic]
pub open spec fn dispatch_metadata_rule<'a, I: Iterator<Item = (&'a str, Option<&'a str>)>>(
    observations: I,
    allowed: bool,
) -> bool {
    let rows = observations.remaining();
    allowed <==> forall|i: int| 0 <= i < rows.len() ==> {
        let row = #[trigger] rows[i];
        row.1 is Some && row.1->Some_0@ == row.0@
    }
}

pub open spec fn allocation_absence_version_rule(version: &str, allowed: bool) -> bool {
    allowed == (cma_runtime_wire::provider_finality::provider_finality_identifier_rule(version@)
        && version@ != "0"@)
}

}
