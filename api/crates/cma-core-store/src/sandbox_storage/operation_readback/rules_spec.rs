verus! {
    pub open spec fn held_observation_projection_rule(
        kind: MajorOpKind, phase: OpExecPhase, full: bool,
    ) -> bool {
        full <==> kind is ProvisionSandbox || kind is ClaimPreparedSandbox
            || (kind is ReviveSandbox && phase is Executing)
    }

    pub open spec fn admitted_numeric_value_rule(
        field: AdmittedNumericField, kind: AdmittedNumber, result: Option<u64>,
    ) -> bool {
        let limit = if kind is Attempt { u32::MAX as int } else { i64::MAX as int };
        match field {
            AdmittedNumericField::Missing => result == if kind is Attempt { Some(0u64) } else { None },
            AdmittedNumericField::Other => result is None,
            AdmittedNumericField::Integer(value) => {
                &&& (result is Some) <==> 0 <= value as int <= limit
                &&& result matches Some(decoded) ==> decoded as int == value as int
            },
        }
    }

    #[verifier::prophetic]
    pub open spec fn admitted_status_read_rule<E, F: FnOnce() -> Result<&'static str, E>>(
        observed: Result<&str, E>, expected: F, result: Result<bool, E>,
    ) -> bool {
        match observed {
            Err(error) => result == Err(error),
            Ok(status) => exists |decoded: Result<&'static str, E>| #[trigger] expected.ensures((), decoded)
                && match decoded {
                    Err(error) => result == Err(error),
                    Ok(persisted) => result == Ok(status@ == persisted@),
                },
        }
    }

    #[verifier::prophetic]
    pub open spec fn admitted_owner_epoch_rule<
        E, P: FnOnce() -> Result<Option<i64>, E>, Q: FnOnce() -> Result<u64, E>
    >(kind: MajorOpKind, retained: P, required: Q, result: Result<u64, E>) -> bool {
        if kind is ReviveSandbox || kind is UpdateSandboxImage {
            exists |decoded: Result<Option<i64>, E>| #[trigger] retained.ensures((), decoded)
                && match decoded {
                    Err(error) => result == Err(error),
                    Ok(None) => result == Ok(0u64),
                    Ok(Some(epoch)) => result matches Ok(value)
                        && value as int == if epoch >= 0 {
                            epoch as int
                        } else {
                            epoch as int + u64::MAX as int + 1
                        },
                }
        } else {
            required.ensures((), result)
        }
    }

    pub open spec fn admitted_shard_match_rule(requested: u16, sandbox: u16, matches: bool) -> bool {
        matches <==> requested == sandbox
    }

    #[verifier::prophetic]
    pub open spec fn admitted_clock_read_rule<O, E, F: FnOnce() -> Result<i64, E>>(
        operation: Result<O, E>, clock: F, result: Result<(O, i64), E>,
    ) -> bool {
        match operation {
            Err(error) => result == Err(error),
            Ok(admitted) => exists |sample: Result<i64, E>| #[trigger] clock.ensures((), sample)
                && match sample {
                    Err(error) => result == Err(error),
                    Ok(now) => result == Ok((admitted, now)),
                },
        }
    }

    pub open spec fn admitted_query_rule(id: &str, shard: u16, query: AdmittedQuery<'_>) -> bool {
        &&& query.id.0@ == "_id"@ && query.id.1@ == id@
        &&& query.shard.0@ == "shard_id"@ && query.shard.1 as int == shard as int
        &&& query.status.0@ == "status"@
        &&& query.status.1@[0]@ == "provisioning"@
        &&& query.status.1@[1]@ == "pausing"@
        &&& query.status.1@[2]@ == "reviving"@
        &&& query.status.1@[3]@ == "rotating"@
        &&& query.phase.0@ == "op_lease.phase"@
        &&& query.phase.1@[0]@ == "executing"@
        &&& query.phase.1@[1]@ == "fencing_rollback"@
        &&& query.retry.0@ == "op_retry_at_ms"@
        &&& query.retry.1@ == "$op_retry_at_ms"@
        &&& query.retry.2@ == "$lte"@
    }

    // The expected status is decoded to one text or one error.
    #[verifier::prophetic]
    pub open spec fn single_status_text_answer<E, F: FnOnce() -> Result<&'static str, E>>(expected: F) -> bool {
        forall |a: Result<&'static str, E>, b: Result<&'static str, E>| #[trigger] expected.ensures((), a) && #[trigger] expected.ensures((), b)
            ==> match (a, b) {
                (Ok(one), Ok(other)) => one@ == other@,
                (Err(one), Err(other)) => one == other,
                _ => false,
            }
    }

    // The retained epoch is decoded with one result.
    #[verifier::prophetic]
    pub open spec fn single_retained_epoch_answer<E, F: FnOnce() -> Result<Option<i64>, E>>(retained: F) -> bool {
        forall |a: Result<Option<i64>, E>, b: Result<Option<i64>, E>| #[trigger] retained.ensures((), a) && #[trigger] retained.ensures((), b) ==> a == b
    }

    // The required epoch is decoded with one result.
    #[verifier::prophetic]
    pub open spec fn single_required_epoch_answer<E, F: FnOnce() -> Result<u64, E>>(required: F) -> bool {
        forall |a: Result<u64, E>, b: Result<u64, E>| #[trigger] required.ensures((), a) && #[trigger] required.ensures((), b) ==> a == b
    }

    // The clock is sampled with one result.
    #[verifier::prophetic]
    pub open spec fn single_clock_sample_answer<E, F: FnOnce() -> Result<i64, E>>(clock: F) -> bool {
        forall |a: Result<i64, E>, b: Result<i64, E>| #[trigger] clock.ensures((), a) && #[trigger] clock.ensures((), b) ==> a == b
    }
}
