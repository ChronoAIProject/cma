use cma_kit_mongo::integer::signed_value;
use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind},
    status::SandboxStatus,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ImageUpdateIngress<'a> {
    pub conjunction: &'static str,
    pub target: [(&'static str, &'a str); 2],
    pub identity: [(&'static str, &'a str); 4],
    pub fence: (&'static str, i64),
    pub projection: (&'static str, i32),
}

/// Rule — Select the exact stored image target or matching Revive follow-up before checking the lease fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_update_ingress_rule(status, &lease, followup, target, sandbox, owner, result)))]
pub fn image_update_ingress<'a>(
    status: SandboxStatus,
    lease: Option<LeaseObservation<'a>>,
    followup: Option<&str>,
    target: &'a str,
    sandbox: &'a str,
    owner: &'a str,
) -> Result<Option<ImageUpdateIngress<'a>>, &'static str> {
    let Some(lease) = lease else {
        return Ok(None);
    };
    let (operation_field, image_field) = match (status, lease.kind) {
        (SandboxStatus::Rotating, MajorOpKind::UpdateSandboxImage) => (
            "op_image_update_target.operation_id",
            "op_image_update_target.target_image",
        ),
        (SandboxStatus::Reviving, MajorOpKind::ReviveSandbox) if matches!(followup, Some(pinned) if pinned == target) => {
            (
                "op_image_update_intent.first_leg_id",
                "op_image_update_intent.target_image",
            )
        }
        _ => return Ok(None),
    };
    let Some(fence) = signed_value(lease.fence) else {
        return Err("in-flight image update fence exceeds the BSON integer range");
    };
    Ok(Some(ImageUpdateIngress {
        conjunction: "$and",
        target: [(operation_field, lease.id), (image_field, target)],
        identity: [
            ("_id", sandbox),
            ("owner", owner),
            ("status", status.as_str()),
            ("op_lease.op_id", lease.id),
        ],
        fence: ("op_lease.op_fence", fence),
        projection: ("_id", 1),
    }))
}
