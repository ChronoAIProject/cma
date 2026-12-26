verus! {
// ActivityResult uses the same snake_case labels as its stored variants.
pub open spec fn result_label(kind: ActivityResult, label: &str) -> bool {
    &&& (kind is Succeeded) == (label@ == "succeeded"@)
    &&& (kind is Refused) == (label@ == "refused"@)
    &&& (kind is Failed) == (label@ == "failed"@)
}

// ActivityChannel uses the same snake_case labels as its stored variants.
pub open spec fn channel_label(kind: ActivityChannel, label: &str) -> bool {
    &&& (kind is Web) == (label@ == "web"@)
    &&& (kind is Api) == (label@ == "api"@)
    &&& (kind is Cli) == (label@ == "cli"@)
    &&& (kind is Sdk) == (label@ == "sdk"@)
    &&& (kind is Service) == (label@ == "service"@)
    &&& (kind is Unknown) == (label@ == "unknown"@)
}

// An unfiltered query starts with 50 records, no continuation and no exclusions.
pub open spec fn unfiltered(q: ActivityQuery) -> bool {
    &&& q.limit == 50 && q.cursor.is_none()
    &&& !q.requests_only && !q.exclude_successful_reads
    &&& q.actor.is_none() && q.action.is_none() && q.result.is_none() && q.channel.is_none()
    &&& q.recorded_from.is_none() && q.recorded_before.is_none()
}
}

pub mod checked {
    pub use super::filters::*;
}
