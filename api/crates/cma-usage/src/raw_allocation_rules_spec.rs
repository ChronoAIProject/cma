use crate::usage_outbox_rules::text_value;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn raw_allocation_field_name(slot: int) -> Seq<char> {
    if slot == 0 { "document_schema_version"@ }
    else if slot == 1 { "record"@ }
    else if slot == 2 { "_id"@ }
    else if slot == 3 { "owner"@ }
    else if slot == 4 { "sandbox_id"@ }
    else if slot == 5 { "revision"@ }
    else if slot == 6 { "started_at"@ }
    else { "ended_at"@ }
}

pub open spec fn raw_allocation_field_rule(key: &str, slot: Option<usize>) -> bool {
    match slot {
        Some(i) => {
            &&& i < 8
            &&& key@ == raw_allocation_field_name(i as int)
            &&& forall |earlier: int| 0 <= earlier < i ==> key@ != #[trigger] raw_allocation_field_name(earlier)
        }
        None => forall |i: int| 0 <= i < 8 ==> key@ != #[trigger] raw_allocation_field_name(i),
    }
}

pub open spec fn raw_allocation_insert_rule<T>(
    previous: &Option<T>, incoming: T, retained: Option<T>,
) -> bool {
    &&& (retained.is_none() == previous.is_some())
    &&& (retained matches Some(value) ==> value == incoming)
}

pub open spec fn raw_allocation_schema_rule(version: Option<i64>, expected: i64, accepted: bool) -> bool {
    accepted == (version == Some(expected))
}

pub open spec fn raw_allocation_identity_rule(
    record: &AllocationEventIdentity<'_>, envelope: &RawAllocationIdentity<'_>, matches: bool,
) -> bool {
    matches == (text_value(envelope.id) == Some(record.id@)
        && text_value(envelope.owner) == Some(record.owner@)
        && text_value(envelope.sandbox) == Some(record.sandbox@)
        && (envelope.revision matches Some(revision) && revision as int == record.revision as int)
        && (envelope.started_at matches Some(start) && start as int == record.started_at as int)
        && (envelope.ended_at matches Some(end) && end as int == record.ended_at as int))
}

}
