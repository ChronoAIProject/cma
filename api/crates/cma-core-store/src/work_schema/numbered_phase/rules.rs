//! Decisions shared by the numbered Sandbox phase filter's BSON fields and guards.

use cma_kit_mongo::integer::signed_value;
use cma_sandbox_domain::lease::MajorOpKind;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PhaseFilterFacts {
    pub is_sandbox: bool,
    pub kind: MajorOpKind,
    pub fence: u64,
    pub owner_epoch: u64,
    pub runtime_generation: u64,
    pub attempt: u32,
    pub require_lease: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PhaseFilterRefusal {
    Resource,
    Fence,
    OwnerEpoch,
    RuntimeGeneration,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PhaseFilterError {
    WrongResource,
    Integer(&'static str),
}

/// Rule — The resource refusal remains distinct from the exact out-of-range BSON field.
#[cfg_attr(verus_keep_ghost, verus_spec(error => ensures numbered_phase_field_error_rule(refusal, error)))]
pub fn phase_filter_field_error(refusal: PhaseFilterRefusal) -> PhaseFilterError {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("op_fence");
        reveal_strlit("owner_epoch");
        reveal_strlit("runtime_generation");
    }
    match refusal {
        PhaseFilterRefusal::Resource => PhaseFilterError::WrongResource,
        PhaseFilterRefusal::Fence => PhaseFilterError::Integer("op_fence"),
        PhaseFilterRefusal::OwnerEpoch => PhaseFilterError::Integer("owner_epoch"),
        PhaseFilterRefusal::RuntimeGeneration => PhaseFilterError::Integer("runtime_generation"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PhaseOwnerEpoch {
    Pending,
    Exact(i64),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PhaseAttempt {
    LegacyZero,
    Exact(i64),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PhaseFilterPlan {
    pub fence: i64,
    pub owner_epoch: PhaseOwnerEpoch,
    pub runtime_generation: i64,
    pub attempt: PhaseAttempt,
    pub require_lease: bool,
}

// Rule — Reject a foreign resource, then out-of-range fence, epoch, and generation; bind the original attempt and lease mode.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures numbered_phase_filter_plan(facts, result)))]
pub fn plan(facts: PhaseFilterFacts) -> Result<PhaseFilterPlan, PhaseFilterRefusal> {
    if !facts.is_sandbox {
        return Err(PhaseFilterRefusal::Resource);
    }
    let Some(fence) = signed_value(facts.fence) else {
        return Err(PhaseFilterRefusal::Fence);
    };
    let Some(epoch) = signed_value(facts.owner_epoch) else {
        return Err(PhaseFilterRefusal::OwnerEpoch);
    };
    let Some(runtime_generation) = signed_value(facts.runtime_generation) else {
        return Err(PhaseFilterRefusal::RuntimeGeneration);
    };
    let owner_epoch = if epoch == 0
        && matches!(
            facts.kind,
            MajorOpKind::ReviveSandbox | MajorOpKind::UpdateSandboxImage
        ) {
        PhaseOwnerEpoch::Pending
    } else {
        PhaseOwnerEpoch::Exact(epoch)
    };
    let attempt = if facts.attempt == 0 {
        PhaseAttempt::LegacyZero
    } else {
        PhaseAttempt::Exact(facts.attempt as i64)
    };
    Ok(PhaseFilterPlan {
        fence,
        owner_epoch,
        runtime_generation,
        attempt,
        require_lease: facts.require_lease,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PhaseBsonTypes {
    One(&'static str),
    Any(&'static [&'static str]),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PhaseTypeGuard<'a> {
    pub field: &'a str,
    pub type_operator: &'static str,
    pub comparison: &'static str,
    pub accepted: PhaseBsonTypes,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PhaseLiveGuard {
    pub comparison: &'static str,
    pub deadline: &'static str,
    pub milliseconds: &'static str,
    pub server_now: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PhaseScalarGuards {
    pub expression: &'static str,
    pub conjunction: &'static str,
    pub fields: [PhaseTypeGuard<'static>; 14],
    pub live: Option<PhaseLiveGuard>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const SIGNED_TYPES: [&str; 2] = ["int", "long"];

/// Require an exact signed BSON integer at the supplied field.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures numbered_phase_integer_guard_rule(field, &result)
))]
pub fn integer_type_guard(field: &str) -> PhaseTypeGuard<'_> {
    type_guard(field, PhaseBsonTypes::Any(&SIGNED_TYPES))
}

// Rule — Attach the BSON type expression and the appropriate comparison.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures numbered_phase_type_guard_rule(field, &accepted, &result)
))]
pub fn type_guard(field: &str, accepted: PhaseBsonTypes) -> PhaseTypeGuard<'_> {
    let comparison = match &accepted {
        PhaseBsonTypes::One(_) => "$eq",
        PhaseBsonTypes::Any(_) => "$in",
    };
    PhaseTypeGuard {
        field,
        type_operator: "$type",
        comparison,
        accepted,
    }
}

// Rule — One tag is a scalar operand. Several tags stay a list, even when the list is empty.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires numbered_phase_operand_single_answer(accepted, scalar, list),
    ensures numbered_phase_operand_rule(accepted, scalar, list, result)
))]
pub fn accepted_operand<T>(
    accepted: PhaseBsonTypes,
    scalar: impl FnOnce(&'static str) -> T,
    list: impl FnOnce(&'static [&'static str]) -> T,
) -> T {
    match accepted {
        PhaseBsonTypes::One(tag) => scalar(tag),
        PhaseBsonTypes::Any(tags) => list(tags),
    }
}

/// Require the same fourteen scalar types and optional strict server-time guard.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures numbered_phase_scalar_guards_rule(plan, &result)
))]
pub fn scalar_guards(plan: &PhaseFilterPlan) -> PhaseScalarGuards {
    let attempt = match plan.attempt {
        PhaseAttempt::LegacyZero => PhaseBsonTypes::Any(&["int", "long", "missing", "null"]),
        PhaseAttempt::Exact(_) => PhaseBsonTypes::Any(&SIGNED_TYPES),
    };
    let epoch = match plan.owner_epoch {
        PhaseOwnerEpoch::Pending => PhaseBsonTypes::Any(&["missing", "null"]),
        PhaseOwnerEpoch::Exact(_) => PhaseBsonTypes::Any(&SIGNED_TYPES),
    };
    let live = if plan.require_lease {
        Some(PhaseLiveGuard {
            comparison: "$gt",
            deadline: "$op_lease.lease_until_ms",
            milliseconds: "$toLong",
            server_now: "$$NOW",
        })
    } else {
        None
    };
    PhaseScalarGuards {
        expression: "$expr",
        conjunction: "$and",
        fields: [
            type_guard("$op_lease", PhaseBsonTypes::One("object")),
            type_guard("$op_quiescence_target", PhaseBsonTypes::One("object")),
            type_guard("$op_attempt", attempt),
            type_guard("$status", PhaseBsonTypes::One("string")),
            type_guard("$op_lease.op_id", PhaseBsonTypes::One("string")),
            type_guard("$op_lease.op_kind", PhaseBsonTypes::One("string")),
            type_guard("$op_lease.owner_member", PhaseBsonTypes::One("string")),
            type_guard("$op_lease.phase", PhaseBsonTypes::One("string")),
            type_guard("$shard_id", PhaseBsonTypes::Any(&SIGNED_TYPES)),
            type_guard("$op_lease.op_fence", PhaseBsonTypes::Any(&SIGNED_TYPES)),
            type_guard(
                "$op_lease.deadline_at_ms",
                PhaseBsonTypes::Any(&SIGNED_TYPES),
            ),
            type_guard(
                "$op_lease.lease_until_ms",
                PhaseBsonTypes::Any(&SIGNED_TYPES),
            ),
            type_guard("$runtime_generation", PhaseBsonTypes::Any(&SIGNED_TYPES)),
            type_guard("$owner_epoch", epoch),
        ],
        live,
    }
}
