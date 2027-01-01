use vstd::arithmetic::power::pow;
use vstd::prelude::proof;

verus! {
    pub open spec fn admitted_workspace_profile_identity_rule(
        id: &str, revision: u32, reference: Option<(&str, u32)>, valid: bool,
    ) -> bool {
        valid <==> (id@.len() > 0 && revision > 0 && (reference is None
            || (reference matches Some((expected_id, expected_revision))
                && (id@, revision) == (expected_id@, expected_revision))))
    }

    pub open spec fn admitted_workspace_profile_digest_rule(stored: &str, computed: Option<&str>, valid: bool) -> bool {
        valid <==> (computed matches Some(digest) && digest@ == stored@)
    }

    pub open spec fn stored_admission_metadata_rule<T>(
        origin: ReplayOrigin, name: StoredAdmissionName<T>, fingerprint: StoredAdmissionFingerprint,
        readback: AdmissionMetadata<T, &str>,
    ) -> bool {
        &&& ((readback is Manual) <==> (origin is Manual && name is Null && fingerprint is Null))
        &&& ((readback is Durable) <==> (!(origin is Manual) && !(name is Missing) && fingerprint is Text))
        &&& (readback matches AdmissionMetadata::Durable { name: selected, fingerprint: retained } ==> {
            &&& match name {
                StoredAdmissionName::Null(value) | StoredAdmissionName::Value(value) => selected == value,
                StoredAdmissionName::Missing => false,
            }
            &&& (fingerprint matches StoredAdmissionFingerprint::Text(text) && retained@ == text@)
        })
    }

    pub open spec fn sandbox_admission_attempt_rule(failures: usize, available: bool) -> bool {
        available <==> failures < 32
    }

    pub open spec fn sandbox_admission_retry_delay_rule(attempt: usize, seed: u64, millis: u64) -> bool {
        let doubles = if attempt <= 1 { 0nat } else if attempt >= 6 { 5nat } else { (attempt - 1) as nat };
        millis == pow(2, doubles) + (seed % 32) as int && 1 <= millis && millis <= 63
    }

    pub open spec fn prepared_refill_identity_rule(
        operation_id: Option<&str>, sandbox_id: &str, outcome: &str,
        result: Option<PreparedRefillIdentity>,
    ) -> bool {
        &&& ((result is Some) <==> (operation_id is Some && outcome@ == "hit"@))
        &&& (result matches Some(identity) ==> {
            &&& (operation_id matches Some(operation) && identity.operation_id@ == operation@)
            &&& identity.reservation_id@ == sandbox_id@
            &&& identity.sandbox_id@ == sandbox_id@
        })
    }

    pub open spec fn prepared_machine_entry_rule(name: &str, value: &str, included: bool) -> bool {
        included <==> (name@ == "CMA_MACHINE_INCLUDED"@ && value@ == "1"@)
    }

    pub open spec fn admission_replay_event_rule<E>(
        replayed_id: &str, created: Option<(&str, E)>, event: Option<E>,
    ) -> bool {
        &&& ((event is Some) <==> (created matches Some((id, _)) && id@ == replayed_id@))
        &&& (event matches Some(value) ==> (created matches Some((_, original)) && value == original))
    }

    /// Only a stored event is compared. The comparison then has one answer.
    #[verifier::prophetic]
    pub open spec fn stored_event_answers<E, F: FnOnce(&E, &E) -> bool>(stored: Option<&E>, expected: &E, same_event: F) -> bool {
        stored matches Some(row) ==> crate::rules::answers_one_result_for(same_event, row, expected)
    }

    #[verifier::prophetic]
    pub open spec fn admission_event_confirmation_rule<E, F: FnOnce(&E, &E) -> bool>(
        stored: Option<&E>, expected: &E, same_event: F, confirmed: bool,
    ) -> bool {
        match stored {
            None => !confirmed,
            Some(row) => same_event.ensures((row, expected), confirmed),
        }
    }

    /// Only a stored Sandbox is compared, and the event only after an equal Sandbox. Each comparison has one answer.
    #[verifier::prophetic]
    pub open spec fn stored_rows_answer<S, E, F: FnOnce(&S, &S) -> bool, G: FnOnce(&E, &E) -> bool>(
        stored_sandbox: Option<&S>, expected_sandbox: &S, same_sandbox: F,
        stored_event: Option<&E>, expected_event: &E, same_event: G,
    ) -> bool {
        stored_sandbox matches Some(row) ==> {
            &&& crate::rules::answers_one_result_for(same_sandbox, row, expected_sandbox)
            &&& (same_sandbox.ensures((row, expected_sandbox), true)
                ==> stored_event_answers(stored_event, expected_event, same_event))
        }
    }

    #[verifier::prophetic]
    pub open spec fn admission_row_confirmation_rule<S, E, F: FnOnce(&S, &S) -> bool, G: FnOnce(&E, &E) -> bool>(
        stored_sandbox: Option<&S>, expected_sandbox: &S, same_sandbox: F,
        stored_event: Option<&E>, expected_event: &E, same_event: G, confirmed: bool,
    ) -> bool {
        match stored_sandbox {
            None => !confirmed,
            Some(row) => exists |equal: bool| #[trigger] same_sandbox.ensures((row, expected_sandbox), equal)
                && (!equal ==> !confirmed)
                && (equal ==> admission_event_confirmation_rule(stored_event, expected_event, same_event, confirmed)),
        }
    }

    /// The driver error is a duplicate or not, with one answer.
    #[verifier::prophetic]
    pub open spec fn insert_failure_answers<E, F: FnOnce(&E) -> bool>(error: E, duplicate_key: F) -> bool {
        crate::rules::answers_one_result_to(duplicate_key, &error)
    }

    #[verifier::prophetic]
    pub open spec fn admission_insert_failure_rule<E, F: FnOnce(&E) -> bool>(
        error: E, duplicate_key: F, result: Result<(), E>,
    ) -> bool {
        exists |duplicate: bool| #[trigger] duplicate_key.ensures((&error,), duplicate)
            && result == if duplicate { Ok(()) } else { Err(error) }
    }

    /// Only a driver error is asked for a duplicate. It then has one answer.
    #[verifier::prophetic]
    pub open spec fn settings_failure_answers<E, F: FnOnce(&E) -> bool>(driver: Option<E>, duplicate_key: F) -> bool {
        driver matches Some(error) ==> crate::rules::answers_one_result_to(duplicate_key, &error)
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

    /// The decoder takes the selected row and has one result for it. Without a row it is not asked.
    #[verifier::prophetic]
    pub open spec fn selected_row_decodes<T, R, E, F: FnOnce(T) -> Result<R, E>>(
        candidate: Result<Option<T>, AmbiguousOrigin>, decode: F,
    ) -> bool {
        candidate matches Ok(Some(row)) ==> crate::rules::answers_one_result_to(decode, row)
    }

}
