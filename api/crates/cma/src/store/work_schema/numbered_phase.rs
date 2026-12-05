use super::{signed, OpExecPhase, OperationContext, OperationResource, SandboxStoreError};
use layer2_core::sandbox::lifecycle::MajorOpKind;
use mongodb::bson::{doc, Bson, Document};

pub(in crate::store) fn exact_integer(field: &str) -> Document {
    doc! { "$in": [{ "$type": field }, ["int", "long"]] }
}

pub(in crate::store) fn sandbox_phase_filter(
    status: &str,
    ctx: &OperationContext,
    phase: OpExecPhase,
    require_lease: bool,
) -> Result<Document, SandboxStoreError> {
    if !matches!(&ctx.resource, OperationResource::Sandbox) {
        return Err(SandboxStoreError::InvalidTransaction(
            "expected a Sandbox operation",
        ));
    }
    let fence = signed(ctx.lease.op_fence, "op_fence").map_err(SandboxStoreError::Corrupt)?;
    let epoch = signed(ctx.owner_epoch, "owner_epoch").map_err(SandboxStoreError::Corrupt)?;
    let pending = epoch == 0
        && matches!(
            ctx.lease.op_kind,
            MajorOpKind::ReviveSandbox | MajorOpKind::UpdateSandboxImage
        );
    let generation =
        signed(ctx.runtime_generation, "runtime_generation").map_err(SandboxStoreError::Corrupt)?;
    let attempt_types = if ctx.attempt == 0 {
        &["int", "long", "missing", "null"][..]
    } else {
        &["int", "long"][..]
    };
    let invalid =
        |error: mongodb::bson::error::Error| SandboxStoreError::Corrupt(error.to_string());
    let mut filter = doc! {
        "_id": ctx.sandbox_id.as_str(),
        "shard_id": i32::from(layer2_core::sandbox_shard_id(ctx.sandbox_id.as_str())),
        "status": status,
        "op_lease.op_id": &ctx.lease.op_id,
        "op_lease.op_kind": mongodb::bson::serialize_to_bson(&ctx.lease.op_kind).map_err(invalid)?,
        "op_lease.op_fence": fence,
        "op_lease.deadline_at_ms": ctx.lease.deadline_at_ms,
        "op_lease.owner_member": &ctx.lease.owner_member,
        "op_lease.phase": mongodb::bson::serialize_to_bson(&phase).map_err(invalid)?,
        "owner_epoch": if pending { Bson::Null } else { Bson::Int64(epoch) },
        "runtime_generation": generation,
        "op_quiescence_target": mongodb::bson::serialize_to_bson(&ctx.quiescence_target).map_err(invalid)?,
        "op_attempt": if ctx.attempt == 0 {
            doc! { "$in": [0_i64, null] }
        } else {
            doc! { "$eq": i64::from(ctx.attempt) }
        },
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
    scalar_guards.push(if pending {
        doc! { "$in": [{ "$type": "$owner_epoch" }, ["missing", "null"]] }
    } else {
        exact_integer("$owner_epoch")
    });
    if require_lease {
        scalar_guards.push(doc! {
            "$gt": ["$op_lease.lease_until_ms", { "$toLong": "$$NOW" }]
        });
    }
    filter.insert("$expr", doc! { "$and": scalar_guards });
    Ok(filter)
}
