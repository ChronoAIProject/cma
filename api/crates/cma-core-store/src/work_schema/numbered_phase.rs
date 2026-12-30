use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, OpExecPhase},
    store::SandboxStoreError,
};
use layer2_core::SandboxId;
use mongodb::bson::{doc, Bson, Document};
use serde::Serialize;

pub mod rules;
use rules::{plan, PhaseAttempt, PhaseFilterFacts, PhaseFilterRefusal, PhaseOwnerEpoch};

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

// formal: no decision — Encode the fixed signed BSON type guard for the supplied field.
pub fn exact_integer(field: &str) -> Document {
    doc! { "$in": [{ "$type": field }, ["int", "long"]] }
}

// formal: core — Bind the exact Sandbox phase, mirrored scalar fields and server-time lease. | BSON Document | Render the validated plan and serialize the original phase and target through the driver. | work_schema::numbered_phase::rules::numbered_phase_filter_plan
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
    let (epoch, epoch_guard) = match plan.owner_epoch {
        PhaseOwnerEpoch::Pending => (
            Bson::Null,
            doc! { "$in": [{ "$type": "$owner_epoch" }, ["missing", "null"]] },
        ),
        PhaseOwnerEpoch::Exact(epoch) => (Bson::Int64(epoch), exact_integer("$owner_epoch")),
    };
    let (attempt, attempt_types): (Document, &[&str]) = match plan.attempt {
        PhaseAttempt::LegacyZero => (
            doc! { "$in": [0_i64, null] },
            &["int", "long", "missing", "null"],
        ),
        PhaseAttempt::Exact(value) => (doc! { "$eq": value }, &["int", "long"]),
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
    let mut scalar_guards = vec![
        doc! { "$eq": [{ "$type": "$op_lease" }, "object"] },
        doc! { "$eq": [{ "$type": "$op_quiescence_target" }, "object"] },
        doc! { "$in": [{ "$type": "$op_attempt" }, attempt_types] },
    ];
    scalar_guards.extend(
        [
            "$status",
            "$op_lease.op_id",
            "$op_lease.op_kind",
            "$op_lease.owner_member",
            "$op_lease.phase",
        ]
        .map(|field| doc! { "$eq": [{ "$type": field }, "string"] }),
    );
    scalar_guards.extend(
        [
            "$shard_id",
            "$op_lease.op_fence",
            "$op_lease.deadline_at_ms",
            "$op_lease.lease_until_ms",
            "$runtime_generation",
        ]
        .map(exact_integer),
    );
    scalar_guards.push(epoch_guard);
    if plan.require_lease {
        scalar_guards.push(doc! {
            "$gt": ["$op_lease.lease_until_ms", { "$toLong": "$$NOW" }]
        });
    }
    filter.insert("$expr", doc! { "$and": scalar_guards });
    Ok(filter)
}
