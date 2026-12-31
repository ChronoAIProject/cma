verus! {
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

    pub open spec fn guarded_pool_rule<T>(qualified: bool, pool: T, result: Option<T>) -> bool {
        result == if qualified { Some(pool) } else { None }
    }
}
