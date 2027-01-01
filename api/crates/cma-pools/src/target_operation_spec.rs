use cma_types::resource_access::has_non_whitespace;
use vstd::string::StringSliceAdditionalSpecFns;
verus! {

pub open spec fn cold_target_request_rule(request: &ColdTargetRequest<'_>, complete: bool) -> bool {
    complete <==> {
        &&& request.pool@.len() > 0 && has_non_whitespace(request.image@)
        &&& request.operation@.len() > 0 && request.owner@.len() > 0
        &&& (request.idle_ttl_ms matches Some(ttl) ==> ttl >= 0)
    }
}

pub open spec fn cold_target_initial_idle_ttl_rule(configured: Option<i64>, stored: i64) -> bool {
    &&& (configured is None ==> stored == 300_000)
    &&& (configured matches Some(requested) ==> stored == requested)
}

pub open spec fn cold_target_reuse_rule(status: WarmPoolStatus, reusable: bool) -> bool {
    reusable <==> status is Preparing || status is Active
}

pub open spec fn operation_names_rule(pool: &str, operation: &str, owner: &str, complete: bool) -> bool {
    complete <==> pool@.len() > 0 && operation@.len() > 0 && owner@.len() > 0
}

pub open spec fn observation_write_rule(failed: bool, last: bool, status: WarmPoolStatus, write: ObservationWrite) -> bool {
    &&& write.ends_lease <==> !failed && last
    &&& write.advances_revision <==> !failed && last && !(status is Draining)
}

pub open spec fn finished_request_rule(
    written: bool, named: bool, ends: bool, operation: Option<&str>, stored: Option<&str>,
    finished: FinishedRequest,
) -> bool {
    let own = operation is Some && stored is Some && operation->0@ == stored->0@;
    finished == if written && named {
        FinishedRequest::Named
    } else if written && ends && own {
        FinishedRequest::Stored
    } else {
        FinishedRequest::None
    }
}

}
