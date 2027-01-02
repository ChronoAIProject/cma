verus! {

pub open spec fn numbered_phase_field_error_rule(
    refusal: PhaseFilterRefusal, error: PhaseFilterError,
) -> bool {
    match refusal {
        PhaseFilterRefusal::Resource => error is WrongResource,
        PhaseFilterRefusal::Fence =>
            error matches PhaseFilterError::Integer(field) && field@ == "op_fence"@,
        PhaseFilterRefusal::OwnerEpoch =>
            error matches PhaseFilterError::Integer(field) && field@ == "owner_epoch"@,
        PhaseFilterRefusal::RuntimeGeneration =>
            error matches PhaseFilterError::Integer(field) && field@ == "runtime_generation"@,
    }
}
    pub open spec fn numbered_phase_filter_plan(
        facts: PhaseFilterFacts,
        result: Result<PhaseFilterPlan, PhaseFilterRefusal>,
    ) -> bool {
        let signed_max = i64::MAX as int;
        let fence_fits = facts.fence as int <= signed_max;
        let epoch_fits = facts.owner_epoch as int <= signed_max;
        let generation_fits = facts.runtime_generation as int <= signed_max;
        let pending_epoch = facts.owner_epoch == 0 &&
            (facts.kind is ReviveSandbox || facts.kind is UpdateSandboxImage);
        match result {
            Err(PhaseFilterRefusal::Resource) => !facts.is_sandbox,
            Err(PhaseFilterRefusal::Fence) => facts.is_sandbox && !fence_fits,
            Err(PhaseFilterRefusal::OwnerEpoch) => facts.is_sandbox && fence_fits && !epoch_fits,
            Err(PhaseFilterRefusal::RuntimeGeneration) =>
                facts.is_sandbox && fence_fits && epoch_fits && !generation_fits,
            Ok(plan) => {
                &&& facts.is_sandbox && fence_fits && epoch_fits && generation_fits
                &&& plan.fence as int == facts.fence as int
                &&& plan.runtime_generation as int == facts.runtime_generation as int
                &&& plan.require_lease == facts.require_lease
                &&& match plan.owner_epoch {
                    PhaseOwnerEpoch::Pending => pending_epoch,
                    PhaseOwnerEpoch::Exact(epoch) => !pending_epoch && epoch as int == facts.owner_epoch as int,
                }
                &&& match plan.attempt {
                    PhaseAttempt::LegacyZero => facts.attempt == 0,
                    PhaseAttempt::Exact(attempt) => facts.attempt > 0 && attempt as int == facts.attempt as int,
                }
            }
        }
    }

    pub open spec fn phase_bson_types_equal(left: PhaseBsonTypes, right: PhaseBsonTypes) -> bool {
        match (left, right) {
            (PhaseBsonTypes::One(a), PhaseBsonTypes::One(b)) => a@ == b@,
            (PhaseBsonTypes::Any(a), PhaseBsonTypes::Any(b)) => a@ == b@,
            _ => false,
        }
    }

    pub open spec fn numbered_phase_type_guard_rule(
        field: &str, accepted: &PhaseBsonTypes, guard: &PhaseTypeGuard<'_>,
    ) -> bool {
        &&& guard.field@ == field@ && guard.type_operator@ == "$type"@
        &&& phase_bson_types_equal(guard.accepted, *accepted)
        &&& (accepted is One ==> guard.comparison@ == "$eq"@)
        &&& (accepted is Any ==> guard.comparison@ == "$in"@)
    }

    #[verifier::prophetic]
    pub open spec fn numbered_phase_operand_single_answer<
        T, Scalar: FnOnce(&'static str) -> T, List: FnOnce(&'static [&'static str]) -> T,
    >(
        accepted: PhaseBsonTypes, scalar: Scalar, list: List,
    ) -> bool {
        match accepted {
            PhaseBsonTypes::One(tag) => {
                &&& scalar.requires((tag,))
                &&& forall |one: T, other: T|
                    #[trigger] scalar.ensures((tag,), one) && #[trigger] scalar.ensures((tag,), other)
                        ==> one == other
            },
            PhaseBsonTypes::Any(tags) => {
                &&& list.requires((tags,))
                &&& forall |one: T, other: T|
                    #[trigger] list.ensures((tags,), one) && #[trigger] list.ensures((tags,), other)
                        ==> one == other
            },
        }
    }

    #[verifier::prophetic]
    pub open spec fn numbered_phase_operand_rule<
        T, Scalar: FnOnce(&'static str) -> T, List: FnOnce(&'static [&'static str]) -> T,
    >(
        accepted: PhaseBsonTypes, scalar: Scalar, list: List, result: T,
    ) -> bool {
        match accepted {
            PhaseBsonTypes::One(tag) => scalar.ensures((tag,), result),
            PhaseBsonTypes::Any(tags) => list.ensures((tags,), result),
        }
    }

    pub open spec fn exact_phase_guard(
        guard: &PhaseTypeGuard<'_>, field: &str, accepted: PhaseBsonTypes,
    ) -> bool {
        numbered_phase_type_guard_rule(field, &accepted, guard)
    }

    pub open spec fn numbered_phase_integer_guard_rule(field: &str, guard: &PhaseTypeGuard<'_>) -> bool {
        &&& guard.field@ == field@
        &&& guard.type_operator@ == "$type"@ && guard.comparison@ == "$in"@
        &&& guard.accepted matches PhaseBsonTypes::Any(tags)
        &&& tags@ == seq!["int", "long"]
    }

    pub open spec fn numbered_phase_scalar_guards_rule(
        plan: &PhaseFilterPlan, result: &PhaseScalarGuards,
    ) -> bool {
        let guards = result.fields@;
        &&& result.expression@ == "$expr"@ && result.conjunction@ == "$and"@
        &&& exact_phase_guard(&guards[0], "$op_lease", PhaseBsonTypes::One("object"))
        &&& exact_phase_guard(&guards[1], "$op_quiescence_target", PhaseBsonTypes::One("object"))
        &&& guards[2].field@ == "$op_attempt"@ && guards[2].comparison@ == "$in"@ && guards[2].type_operator@ == "$type"@
        &&& (guards[2].accepted matches PhaseBsonTypes::Any(tags) &&
            tags@ == (if plan.attempt is LegacyZero { seq!["int", "long", "missing", "null"] } else { seq!["int", "long"] }))
        &&& exact_phase_guard(&guards[3], "$status", PhaseBsonTypes::One("string"))
        &&& exact_phase_guard(&guards[4], "$op_lease.op_id", PhaseBsonTypes::One("string"))
        &&& exact_phase_guard(&guards[5], "$op_lease.op_kind", PhaseBsonTypes::One("string"))
        &&& exact_phase_guard(&guards[6], "$op_lease.owner_member", PhaseBsonTypes::One("string"))
        &&& exact_phase_guard(&guards[7], "$op_lease.phase", PhaseBsonTypes::One("string"))
        &&& numbered_phase_integer_guard_rule("$shard_id", &guards[8])
        &&& numbered_phase_integer_guard_rule("$op_lease.op_fence", &guards[9])
        &&& numbered_phase_integer_guard_rule("$op_lease.deadline_at_ms", &guards[10])
        &&& numbered_phase_integer_guard_rule("$op_lease.lease_until_ms", &guards[11])
        &&& numbered_phase_integer_guard_rule("$runtime_generation", &guards[12])
        &&& guards[13].field@ == "$owner_epoch"@ && guards[13].comparison@ == "$in"@ && guards[13].type_operator@ == "$type"@
        &&& (guards[13].accepted matches PhaseBsonTypes::Any(tags) &&
            tags@ == (if plan.owner_epoch is Pending { seq!["missing", "null"] } else { seq!["int", "long"] }))
        &&& (match &result.live {
            Some(live) => plan.require_lease && live.comparison@ == "$gt"@
                && live.deadline@ == "$op_lease.lease_until_ms"@
                && live.milliseconds@ == "$toLong"@ && live.server_now@ == "$$NOW"@,
            None => !plan.require_lease,
        })
    }
}
