use crate::usage_outbox_rules::text_value;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn capture_link_rule(
    fresh: bool, previous: u64, previous_end: u64, revision: u64,
    started: u64, kind: &UsageEventKind, result: &CaptureLink,
) -> bool {
    &&& (fresh ==> result.previous.is_none() && !result.gap)
    &&& (!fresh ==> {
        &&& result.previous == Some(previous)
        &&& !result.gap == (previous as int + 1 == revision as int
            && previous_end == started && !(kind is Baseline))
    })
}

pub open spec fn capture_writes_rule(
    fresh: bool, revision: u64, ended: u64, writes: &CaptureWrites,
) -> bool {
    &&& writes.steps@.len() == 3
    &&& writes.steps@[0] is Source
    &&& (writes.steps@[1] is StreamInsert) == fresh
    &&& (writes.steps@[1] is StreamReplace) == !fresh
    &&& writes.steps@[2] is CompletenessFence
    &&& writes.revision == revision
    &&& writes.ended == ended
}

pub open spec fn capture_parent_fields_rule(
    sandbox: &str, owner: &str, namespace: &str, issuer: &str, result: &CaptureParentFields<'_>,
) -> bool {
    &&& result.sandbox@ == sandbox@
    &&& result.owner@ == owner@
    &&& result.namespace@ == namespace@
    &&& result.issuer@ == issuer@
}

pub open spec fn capture_key_fields_rule(
    sandbox: &str, namespace: &str, created_at: u64, result: (&str, &str, u64),
) -> bool {
    &&& result.0@ == sandbox@
    &&& result.1@ == namespace@
    &&& result.2 == created_at
}

pub open spec fn capture_resource_fields_rule(
    runtime: Option<(&str, Option<u64>)>, home: Option<CaptureHome<'_>>, fields: &PayloadResourceFields<'_>,
) -> bool {
    let receipt = match home {
        Some(home) if !home.released => home.receipt,
        _ => None,
    };
    &&& (match runtime {
        Some((id, generation)) => text_value(fields.runtime_id) == Some(id@)
            && fields.runtime_generation == generation,
        None => fields.runtime_id.is_none() && fields.runtime_generation.is_none(),
    })
    &&& (match receipt {
        Some((id, generation)) => text_value(fields.home_id) == Some(id@)
            && text_value(fields.home_generation) == Some(generation@),
        None => fields.home_id.is_none() && fields.home_generation.is_none(),
    })
}

pub open spec fn capture_resources_rule<T>(previous: T, current: T, result: &CaptureResources<T>) -> bool {
    result.retained == previous && result.successor == current
}

}
