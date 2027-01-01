use cma_operation_runner::fenced_timeout::{OperationContext, OperationResource};
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, OpExecPhase},
    store::SandboxStoreError,
};
use layer2_core::SandboxId;
use mongodb::bson::{doc, Bson, Document};
use serde::Serialize;

pub mod rules;
use rules::{
    accepted_operand, integer_type_guard, plan, scalar_guards, PhaseAttempt, PhaseFilterFacts,
    PhaseFilterRefusal, PhaseOwnerEpoch, PhaseTypeGuard,
};

/// Select the exact numbered Sandbox operation that this context holds.
// formal: core — Project the held operation into the phase filter. | BSON and Serde | The context supplies its resource, lease, counters and pinned target. | work_schema::numbered_phase::rules::plan
pub fn operation_phase_filter(
    status: &str,
    ctx: &OperationContext,
    phase: OpExecPhase,
    require_lease: bool,
) -> Result<Document, SandboxStoreError> {
    sandbox_phase_filter(
        status,
        &SandboxPhaseContext {
            is_sandbox: matches!(&ctx.resource, OperationResource::Sandbox),
            sandbox_id: &ctx.sandbox_id,
            lease: &ctx.lease,
            owner_epoch: ctx.owner_epoch,
            runtime_generation: ctx.runtime_generation,
            attempt: ctx.attempt,
            quiescence_target: &ctx.quiescence_target,
        },
        phase,
        require_lease,
    )
}

/// The retained operation fields used by the BSON predicate.
pub struct SandboxPhaseContext<'a, Q> {
    pub is_sandbox: bool,
    pub sandbox_id: &'a SandboxId,
    pub lease: &'a ActiveOpLease,
    pub owner_epoch: u64,
    pub runtime_generation: u64,
    pub attempt: u32,
    pub quiescence_target: &'a Q,
}

// formal: blocked — Render the exact signed BSON field guard. | BSON Document | integer_type_guard supplies the original operand and both allowed tags. | numbered_phase::exact_integer_keeps_the_supplied_field_and_both_signed_types
pub fn exact_integer(field: &str) -> Document {
    render_type_guard(integer_type_guard(field))
}

// formal: core — Encode the supplied BSON type expression with its declared operand shape. | BSON Document | The guard supplies the field, both operators and the accepted tags. | work_schema::numbered_phase::rules::accepted_operand
fn render_type_guard(guard: PhaseTypeGuard<'_>) -> Document {
    let field_type = doc! { (guard.type_operator): guard.field };
    let accepted = accepted_operand(
        guard.accepted,
        |tag| Bson::String(tag.to_owned()),
        |tags| Bson::Array(tags.iter().map(|tag| Bson::from(*tag)).collect()),
    );
    doc! { (guard.comparison): [field_type, accepted] }
}

// formal: blocked — Encode the BSON phase query and its exact scalar guards. | BSON and Serde | plan selects custody and scalar_guards supplies the ordered mirrored-field and strict server-time expressions. | numbered_phase::numbered_phase_predicate_keeps_legacy_custody_and_strict_server_time
pub fn sandbox_phase_filter<Q: Serialize>(
    status: &str,
    ctx: &SandboxPhaseContext<'_, Q>,
    phase: OpExecPhase,
    require_lease: bool,
) -> Result<Document, SandboxStoreError> {
    let plan = plan(PhaseFilterFacts {
        is_sandbox: ctx.is_sandbox,
        kind: ctx.lease.op_kind,
        fence: ctx.lease.op_fence,
        owner_epoch: ctx.owner_epoch,
        runtime_generation: ctx.runtime_generation,
        attempt: ctx.attempt,
        require_lease,
    })
    .map_err(|refusal| {
        let field = match refusal {
            PhaseFilterRefusal::Resource => {
                return SandboxStoreError::InvalidTransaction("expected a Sandbox operation")
            }
            PhaseFilterRefusal::Fence => "op_fence",
            PhaseFilterRefusal::OwnerEpoch => "owner_epoch",
            PhaseFilterRefusal::RuntimeGeneration => "runtime_generation",
        };
        SandboxStoreError::Corrupt(format!("{field} exceeds the BSON integer range"))
    })?;
    let epoch = match plan.owner_epoch {
        PhaseOwnerEpoch::Pending => Bson::Null,
        PhaseOwnerEpoch::Exact(epoch) => Bson::Int64(epoch),
    };
    let attempt = match plan.attempt {
        PhaseAttempt::LegacyZero => doc! { "$in": [0_i64, null] },
        PhaseAttempt::Exact(value) => doc! { "$eq": value },
    };
    let invalid =
        |error: mongodb::bson::error::Error| SandboxStoreError::Corrupt(error.to_string());
    let mut filter = doc! {
        "_id": ctx.sandbox_id.as_str(),
        "shard_id": i32::from(layer2_core::sandbox_shard_id(ctx.sandbox_id.as_str())),
        "status": status,
        "op_lease.op_id": &ctx.lease.op_id,
        "op_lease.op_kind": mongodb::bson::serialize_to_bson(&ctx.lease.op_kind).map_err(invalid)?,
        "op_lease.op_fence": plan.fence,
        "op_lease.deadline_at_ms": ctx.lease.deadline_at_ms,
        "op_lease.owner_member": &ctx.lease.owner_member,
        "op_lease.phase": mongodb::bson::serialize_to_bson(&phase).map_err(invalid)?,
        "owner_epoch": epoch,
        "runtime_generation": plan.runtime_generation,
        "op_quiescence_target": mongodb::bson::serialize_to_bson(ctx.quiescence_target).map_err(invalid)?,
        "op_attempt": attempt,
    };
    let guards = scalar_guards(&plan);
    let mut terms: Vec<_> = guards.fields.into_iter().map(render_type_guard).collect();
    if let Some(live) = guards.live {
        terms.push(doc! {
            (live.comparison): [live.deadline, { (live.milliseconds): live.server_now }]
        });
    }
    filter.insert(guards.expression, doc! { (guards.conjunction): terms });
    Ok(filter)
}
