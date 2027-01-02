use vstd::string::StringSliceAdditionalSpecFns;
use cma_types::resource_access::digest_rule;
use crate::home_recovery::has_control_character;

verus! {

pub open spec fn attachment_evidence_rule<T, E>(observed: Result<T, E>, evidence: Option<T>) -> bool {
    (observed matches Ok(value) && evidence == Some(value))
        || (observed is Err && evidence is None)
}

pub open spec fn restore_identifier_rule(value: &str) -> bool {
    &&& 1 <= value.spec_bytes().len() <= 512
    &&& value@.len() > 0
    &&& !value@[0].is_whitespace()
    &&& !value@.last().is_whitespace()
    &&& !has_control_character(value@)
}

pub open spec fn optional_restore_identifier(value: Option<&str>) -> bool {
    value is Some ==> restore_identifier_rule(value->0)
}

pub open spec fn restore_record_rule(
    restore: &str, backup: &str, operation: &str, requester: &str, key: &str,
    requested_at: Option<u64>, observed_at: Option<u64>, observed: Option<&str>, attested: Option<&str>,
) -> bool {
    restore_identifier_rule(restore) && restore_identifier_rule(backup)
        && restore_identifier_rule(operation) && restore_identifier_rule(requester)
        && digest_rule(key.spec_bytes()) && requested_at is Some && observed_at is Some
        && optional_restore_identifier(observed) && optional_restore_identifier(attested)
}

pub open spec fn restore_receipt_header_rule(
    inventory: &str, home: &str, generation: u64, restored_to: Option<u64>, completed_at: Option<u64>,
) -> bool {
    digest_rule(inventory.spec_bytes()) && restore_identifier_rule(home)
        && generation > 0 && restored_to is Some && completed_at is Some
}

pub open spec fn outside_roster(value: &str, roster: Seq<&str>) -> bool {
    forall |i: int| 0 <= i < roster.len() ==> (#[trigger] roster[i])@ != value@
}

pub open spec fn restore_roster_prefix(values: Seq<&str>, end: int) -> bool {
    &&& forall |i: int| 0 <= i < end ==> restore_identifier_rule(#[trigger] values[i])
    &&& forall |i: int, j: int| 0 <= i < j < end ==>
        (#[trigger] values[i])@ != (#[trigger] values[j])@
}

pub open spec fn restore_roster_rule(values: Seq<&str>) -> bool {
    restore_roster_prefix(values, values.len() as int)
}

pub open spec fn restore_disjoint_rule(covered: Seq<&str>, uncovered: Seq<&str>) -> bool {
    forall |i: int| 0 <= i < covered.len() ==> outside_roster(#[trigger] covered[i], uncovered)
}

pub open spec fn superseded_home_header_rule(
    restore: &str, generation: u64, high_water: u64, superseded_at: Option<u64>,
) -> bool {
    restore_identifier_rule(restore) && 0 < generation <= high_water && superseded_at is Some
}

pub open spec fn same_restore_location(left: (Option<&str>, &str, &str), right: (Option<&str>, &str, &str)) -> bool {
    &&& (left.0 is Some) == (right.0 is Some)
    &&& left.0 is Some ==> left.0->0@ == right.0->0@
    &&& left.1@ == right.1@
    &&& left.2@ == right.2@
}

pub open spec fn superseded_home_authority_rule(
    recorded: &str, observed: &str, old: (Option<&str>, &str, &str),
    current: Option<(Option<&str>, &str, &str)>, previous: Seq<&str>,
) -> bool {
    recorded@ == observed@ && (current is Some ==> !same_restore_location(old, current->0))
        && outside_roster(recorded, previous)
}

}
