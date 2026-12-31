verus! {
    #[verifier::prophetic]
    pub open spec fn admission_insert_failure_rule<E, F: FnOnce(&E) -> bool>(
        error: E, duplicate_key: F, result: Result<(), E>,
    ) -> bool {
        exists |duplicate: bool| #[trigger] duplicate_key.ensures((&error,), duplicate)
            && result == if duplicate { Ok(()) } else { Err(error) }
    }

    #[verifier::prophetic]
    pub open spec fn admission_settings_failure_rule<E, F: FnOnce(&E) -> bool>(
        driver: Option<E>, duplicate_key: F, result: AdmissionSettingsFailure<E>,
    ) -> bool {
        match driver {
            None => result is Unreadable,
            Some(error) => exists |duplicate: bool| #[trigger] duplicate_key.ensures((&error,), duplicate)
                && result == if duplicate { AdmissionSettingsFailure::Retry(error) }
                    else { AdmissionSettingsFailure::Driver(error) },
        }
    }

    pub open spec fn origin_query_rule(
        owner: &str, origin: ReplayOrigin, query: Option<ReplayQuery>,
    ) -> bool {
        &&& ((query is None) <==> (origin is Manual))
        &&& match query {
            None => true,
            Some(plan) => {
                &&& plan.owner@ == owner@
                &&& plan.either@ == "$or"@
                &&& plan.query_owner@ == "owner"@ && plan.record_owner@ == "record.owner"@
                &&& plan.query_kind@ == "origin_type"@ && plan.record_kind@ == "record.origin.type"@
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

    #[verifier::prophetic]
    pub open spec fn decode_unique_replay_rule<T, R, E, F: FnOnce(T) -> Result<R, E>>(
        candidate: Result<Option<T>, AmbiguousOrigin>, decode: F,
        result: Result<Option<R>, ReplayDecodeError<E>>,
    ) -> bool {
        match candidate {
            Err(_) => result == Err(ReplayDecodeError::Ambiguous),
            Ok(None) => result == Ok(None),
            Ok(Some(row)) => exists |decoded: Result<R, E>| #[trigger] decode.ensures((row,), decoded)
                && match decoded {
                    Ok(value) => result == Ok(Some(value)),
                    Err(error) => result == Err(ReplayDecodeError::Decode(error)),
                },
        }
    }

    pub open spec fn replay_lookup_plan_rule<T>(filter: T, plan: (T, i64)) -> bool {
        plan.0 == filter && plan.1 == 2
    }

    pub open spec fn required_replay_filter_rule<T>(
        filter: Option<T>, result: Result<T, &str>,
    ) -> bool {
        &&& (filter matches Some(value) ==> result == Ok(value))
        &&& (filter is None ==> (result matches Err(reason)
            && reason@ == "manual origin has no replay identity"@))
    }
}
