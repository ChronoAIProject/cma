verus! {
    pub open spec fn recovery_legacy_publication_rule(
        target: Option<u64>, event: LegacyPublication, published: bool,
    ) -> bool {
        published <==> (target matches Some(required) && (match event {
            LegacyPublication::Opened(recorded) | LegacyPublication::Retired(recorded) => required <= recorded,
            LegacyPublication::Other => false,
        }))
    }

    pub open spec fn recovery_required_generation_rule(
        required: bool, generation: Option<u64>, result: Result<Option<u64>, MissingRecoveryGeneration>,
    ) -> bool {
        &&& (required && generation is None ==> result == Err(MissingRecoveryGeneration))
        &&& ((!required || generation is Some) ==> result == Ok(generation))
    }

    pub open spec fn recovery_generation_publication_rule(
        required: bool, generation: Option<u64>, opened: u64, retired: u64, published: bool,
    ) -> bool {
        published <==> (required && (generation matches Some(target) && (target <= opened || target <= retired)))
    }

    /// Only a captured Agent is compared. The comparison then has one answer.
    #[verifier::prophetic]
    pub open spec fn captured_agent_answers<T, F: FnOnce(&T, &T) -> bool>(source: Option<(&T, u64, u64)>, agent: &T, same_agent: F) -> bool {
        source matches Some((captured, _, _)) ==> crate::rules::answers_one_result_for(same_agent, captured, agent)
    }

    #[verifier::prophetic]
    pub open spec fn recovery_agent_generations_rule<T, F: FnOnce(&T, &T) -> bool>(
        source: Option<(&T, u64, u64)>, agent: &T, same_agent: F,
        result: Result<Option<(u64, u64)>, RecoveryAgentConflict>,
    ) -> bool {
        match source {
            None => result == Ok(None),
            Some((captured, opened, retired)) =>
                exists |same: bool| #[trigger] same_agent.ensures((captured, agent), same)
                    && result == if same { Ok(Some((opened, retired))) } else { Err(RecoveryAgentConflict) },
        }
    }

    pub open spec fn recovery_admission_generation_rule(high_water: u64, next: Option<u64>) -> bool {
        &&& ((next is None) <==> high_water == u64::MAX)
        &&& (next matches Some(generation) ==> generation as int == high_water as int + 1)
    }

    pub open spec fn claim_guard_identity_rule(
        guard: ClaimGuardIdentity<'_>, operation: ClaimGuardIdentity<'_>, accepted: bool,
    ) -> bool {
        accepted == (
            (guard.operation_id@, guard.origin_fence, guard.runtime_generation, guard.claim_key@)
                == (operation.operation_id@, operation.origin_fence, operation.runtime_generation, operation.claim_key@)
        )
    }

    pub open spec fn initial_home_read_rule(
        operation: RecoveryOperation, phase: RecoveryPhase, read: bool,
    ) -> bool {
        read == ((operation is Provision) && (phase is Executing))
    }

    pub open spec fn home_record_rule<T>(
        detached: Option<&T>, guard: Option<&T>, record: HomeRecord<T>,
    ) -> bool {
        match record {
            HomeRecord::Detached(row) => detached == Some(row),
            HomeRecord::Guard(row) => (detached is None) && guard == Some(row),
            HomeRecord::Missing => (detached is None) && (guard is None),
        }
    }

    pub open spec fn readable_home_record_rule<T>(
        detached: StoredValue<&T>, guard: StoredValue<&T>, record: Result<HomeRecord<T>, ()>,
    ) -> bool {
        match record {
            Ok(HomeRecord::Detached(row)) => detached == StoredValue::Present(row),
            Ok(HomeRecord::Guard(row)) => detached is Absent && guard == StoredValue::Present(row),
            Ok(HomeRecord::Missing) => detached is Absent && guard is Absent,
            Err(_) => detached is Malformed || (detached is Absent && guard is Malformed),
        }
    }

    pub open spec fn guarded_pool_rule<T>(qualified: bool, pool: T, result: Option<T>) -> bool {
        result == if qualified { Some(pool) } else { None }
    }
}
