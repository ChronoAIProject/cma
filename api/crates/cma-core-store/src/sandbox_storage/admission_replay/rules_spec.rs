verus! {
    pub open spec fn origin_query_rule(
        owner: &str, origin: ReplayOrigin, query: Option<ReplayQuery>,
    ) -> bool {
        &&& ((query is None) <==> (origin is Manual))
        &&& match query {
            None => true,
            Some(plan) => {
                &&& plan.owner@ == owner@
                &&& match origin {
                    ReplayOrigin::Manual => false,
                    ReplayOrigin::Trigger(launch) => {
                        &&& plan.id@ == launch@
                        &&& plan.kind@ == "trigger"@
                        &&& plan.query_field@ == "origin_launch_id"@
                        &&& plan.record_field@ == "record.origin.launch_id"@
                    },
                    ReplayOrigin::Lifecycle(operation) => {
                        &&& plan.id@ == operation@
                        &&& plan.kind@ == "lifecycle"@
                        &&& plan.query_field@ == "origin_operation_id"@
                        &&& plan.record_field@ == "record.origin.operation_id"@
                    },
                }
            },
        }
    }

    pub open spec fn unique_candidate_rule<T>(documents: &[T], candidate: Result<Option<&T>, AmbiguousOrigin>) -> bool {
        &&& ((candidate == Ok(None)) <==> documents@.len() == 0)
        &&& ((candidate is Err) <==> documents@.len() > 1)
        &&& documents@.len() == 1 ==> (candidate matches Ok(Some(row)) && *row == documents@[0])
    }

    pub open spec fn replay_fingerprint_rule<T>(
        stored: &str, requested: &str, sandbox: T, result: Option<T>,
    ) -> bool {
        &&& ((result is None) <==> stored@ != requested@)
        &&& match result { Some(retained) => retained == sandbox, None => true }
    }
}
