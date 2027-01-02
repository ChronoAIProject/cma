use cma_core_store::work_schema::numbered_phase::rules::*;
use cma_sandbox_domain::lease::MajorOpKind;
use vstd::prelude::*;

verus! {
    fn each_phase_refusal_names_its_original_field() {
        let resource = phase_filter_field_error(PhaseFilterRefusal::Resource);
        let fence = phase_filter_field_error(PhaseFilterRefusal::Fence);
        let epoch = phase_filter_field_error(PhaseFilterRefusal::OwnerEpoch);
        let generation = phase_filter_field_error(PhaseFilterRefusal::RuntimeGeneration);
        proof {
            reveal_strlit("op_fence");
            reveal_strlit("owner_epoch");
            reveal_strlit("runtime_generation");
        }
        let ghost expected = resource is WrongResource
            && (fence matches PhaseFilterError::Integer(field) && field@ == "op_fence"@)
            && (epoch matches PhaseFilterError::Integer(field) && field@ == "owner_epoch"@)
            && (generation matches PhaseFilterError::Integer(field) && field@ == "runtime_generation"@);
        assert(expected); // checks numbered_phase_field_error_rule with numbered_phase_client::each_phase_refusal_names_its_original_field in numbered_phase::numbered_phase_predicate_keeps_legacy_custody_and_strict_server_time
    }

    fn pending_revive_uses_legacy_attempt_and_requires_the_live_lease() {
        let facts = PhaseFilterFacts {
            is_sandbox: true,
            kind: MajorOpKind::ReviveSandbox,
            fence: 7,
            owner_epoch: 0,
            runtime_generation: 14,
            attempt: 0,
            require_lease: true,
        };
        let result = plan(facts);
        assert(result matches Ok(p) && p.owner_epoch is Pending && p.attempt is LegacyZero && p.require_lease && p.fence == 7 && p.runtime_generation == 14); // checks numbered_phase_filter_plan with pending_revive_uses_legacy_attempt_and_requires_the_live_lease in numbered_phase::numbered_phase_predicate_keeps_legacy_custody_and_strict_server_time
    }

    fn other_kinds_keep_exact_epoch_and_attempt() {
        let result = plan(PhaseFilterFacts {
            is_sandbox: true,
            kind: MajorOpKind::PauseSandbox,
            fence: 12,
            owner_epoch: 0,
            runtime_generation: 17,
            attempt: u32::MAX,
            require_lease: false,
        });
        assert(result matches Ok(p)
            && (p.owner_epoch matches PhaseOwnerEpoch::Exact(epoch) && epoch == 0)
            && (p.attempt matches PhaseAttempt::Exact(attempt) && attempt == 4_294_967_295)
            && !p.require_lease);
    }

    fn resource_then_fence_then_epoch_then_generation() {
        let facts = PhaseFilterFacts {
            is_sandbox: false,
            kind: MajorOpKind::UpdateSandboxImage,
            fence: u64::MAX,
            owner_epoch: u64::MAX,
            runtime_generation: u64::MAX,
            attempt: 4,
            require_lease: false,
        };
        let foreign = plan(facts);
        assert(foreign matches Err(PhaseFilterRefusal::Resource));
        let bad_fence = plan(PhaseFilterFacts { is_sandbox: true, ..facts });
        assert(bad_fence matches Err(PhaseFilterRefusal::Fence));
        let bad_epoch = plan(PhaseFilterFacts { is_sandbox: true, fence: 1, ..facts });
        assert(bad_epoch matches Err(PhaseFilterRefusal::OwnerEpoch));
        let bad_generation = plan(PhaseFilterFacts { is_sandbox: true, fence: 1, owner_epoch: 0, ..facts });
        assert(bad_generation matches Err(PhaseFilterRefusal::RuntimeGeneration));
    }

    fn signed_bson_guard_keeps_exact_field(field: &str) {
        let guard = integer_type_guard(field);
        let known = integer_type_guard("$op_lease.op_fence");
        let ghost every = guard.field@ == field@ && known.field@ == "$op_lease.op_fence"@
            && known.type_operator@ == "$type"@ && known.comparison@ == "$in"@
            && (known.accepted matches PhaseBsonTypes::Any(tags) && tags@ == seq!["int", "long"]);
        assert(every); // checks numbered_phase_integer_guard_rule with signed_bson_guard_keeps_exact_field in numbered_phase::exact_integer_keeps_the_supplied_field_and_both_signed_types
    }

    fn bson_comparison_matches_operand_shape(field: &str) {
        let single = type_guard(field, PhaseBsonTypes::One("object"));
        let multiple = type_guard(field, PhaseBsonTypes::Any(&["missing", "null"]));
        let empty = type_guard(field, PhaseBsonTypes::Any(&[]));
        let ghost every = single.field@ == field@ && single.comparison@ == "$eq"@
            && multiple.comparison@ == "$in"@ && multiple.type_operator@ == "$type"@
            && empty.comparison@ == "$in"@
            && (multiple.accepted matches PhaseBsonTypes::Any(tags) && tags@ == seq!["missing", "null"]);
        assert(every); // checks numbered_phase_type_guard_rule with bson_comparison_matches_operand_shape in numbered_phase::numbered_phase_predicate_keeps_legacy_custody_and_strict_server_time
    }

    fn one_tag_is_a_scalar_and_several_stay_a_list() {
        let scalar = |tag: &'static str| -> (shape: u8) ensures shape == 1 { 1 };
        let list = |tags: &'static [&'static str]| -> (shape: u8) ensures shape == 2 { 2 };
        let no_scalar = |tag: &'static str| -> (shape: u8) requires false { 1 };
        let no_list = |tags: &'static [&'static str]| -> (shape: u8) requires false { 2 };
        let one = accepted_operand(PhaseBsonTypes::One("object"), scalar, no_list);
        let several = accepted_operand(PhaseBsonTypes::Any(&["int", "long"]), no_scalar, list);
        let empty = accepted_operand(PhaseBsonTypes::Any(&[]), no_scalar, list);
        assert(one == 1 && several == 2 && empty == 2); // checks numbered_phase_operand_rule with one_tag_is_a_scalar_and_several_stay_a_list in numbered_phase::one_type_is_a_scalar_and_several_types_stay_a_list
    }

    proof fn the_selected_operand_has_one_answer<
        T, Scalar: FnOnce(&'static str) -> T, List: FnOnce(&'static [&'static str]) -> T,
    >(
        accepted: PhaseBsonTypes, scalar: Scalar, list: List, one: T, other: T,
    )
        requires numbered_phase_operand_single_answer(accepted, scalar, list),
            numbered_phase_operand_rule(accepted, scalar, list, one),
            numbered_phase_operand_rule(accepted, scalar, list, other),
        ensures one == other,
    {
    }

    fn a_vague_scalar_or_list_is_refused_only_when_selected() {
        let scalar = |tag: &'static str| -> (shape: u8) ensures shape == 1 { 1 };
        let list = |tags: &'static [&'static str]| -> (shape: u8) ensures shape == 2 { 2 };
        let vague_scalar = |tag: &'static str| -> (shape: u8) ensures true { 1 };
        let vague_list = |tags: &'static [&'static str]| -> (shape: u8) ensures true { 2 };
        let tags: &'static [&'static str] = &[];
        assert(vague_scalar.ensures(("object",), 1u8) && vague_scalar.ensures(("object",), 2u8));
        assert(vague_list.ensures((tags,), 1u8) && vague_list.ensures((tags,), 2u8));
        assert(!numbered_phase_operand_single_answer(PhaseBsonTypes::One("object"), vague_scalar, list));
        assert(!numbered_phase_operand_single_answer(PhaseBsonTypes::Any(tags), scalar, vague_list));
        assert(numbered_phase_operand_single_answer(PhaseBsonTypes::One("object"), scalar, vague_list));
        assert(numbered_phase_operand_single_answer(PhaseBsonTypes::Any(tags), vague_scalar, list));
    }

    fn scalar_types_and_live_clock_follow_the_admitted_plan(plan: &PhaseFilterPlan) {
        let actual = scalar_guards(plan);
        let history = scalar_guards(&PhaseFilterPlan {
            fence: 7, owner_epoch: PhaseOwnerEpoch::Exact(7), runtime_generation: 8,
            attempt: PhaseAttempt::Exact(9), require_lease: false,
        });
        let pending = scalar_guards(&PhaseFilterPlan {
            fence: 7, owner_epoch: PhaseOwnerEpoch::Pending, runtime_generation: 8,
            attempt: PhaseAttempt::LegacyZero, require_lease: true,
        });
        let ghost historical_attempt = history.fields@[2].accepted matches PhaseBsonTypes::Any(tags)
            && tags@ == seq!["int", "long"];
        let ghost pending_epoch = pending.fields@[13].accepted matches PhaseBsonTypes::Any(tags)
            && tags@ == seq!["missing", "null"];
        let ghost strict_clock = pending.live matches Some(ref live)
            && live.comparison@ == "$gt"@ && live.deadline@ == "$op_lease.lease_until_ms"@
            && live.milliseconds@ == "$toLong"@ && live.server_now@ == "$$NOW"@;
        assert((actual.live is Some) == plan.require_lease && historical_attempt && history.live is None && pending_epoch && strict_clock); // checks numbered_phase_scalar_guards_rule with scalar_types_and_live_clock_follow_the_admitted_plan in numbered_phase::numbered_phase_predicate_keeps_legacy_custody_and_strict_server_time
    }
}
