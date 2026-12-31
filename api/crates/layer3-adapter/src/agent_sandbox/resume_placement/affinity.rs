use super::{rejected, Result};
use cma_sandbox_adapter::resume_affinity::{self, CLEARED};
use cma_sandbox_adapter::resume_placement::{
    decode, encode, valid_node, Placement, RequestIdentity,
};
use kube::api::DynamicObject;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ClearedPlacement {
    node: String,
    successor: RequestIdentity,
}

// formal: blocked — Keep the original cleared placement decoding and successor authority checks. | Serde and Layer 3 typed RequestIdentity | Pass the actual validated node only when both members match its retained successor. | native_resume_affinity_preserves_order_and_operator_terms
pub(in crate::agent_sandbox) fn verify_affinity(
    actual: &DynamicObject,
    desired: &DynamicObject,
    admitted_spec: &mut Value,
) -> Result<()> {
    resume_affinity::verify_affinity(
        actual,
        desired,
        admitted_spec,
        || placement_node(desired),
        || decode::<ClearedPlacement>(actual, CLEARED).map_err(rejected),
        |cleared| {
            if !valid_node(&cleared.node)
                || !cleared.successor.matches_member(actual)
                || !cleared.successor.matches_member(desired)
            {
                return Err(rejected(
                    "cleared native resume placement differs from successor authority",
                ));
            }
            Ok(cleared.node)
        },
        rejected,
    )
}

// formal: core — Use the original generation and digest for the retained cleared record. | cma_sandbox_adapter::resume_affinity::generation_patch
pub(in crate::agent_sandbox) fn generation_patch(
    actual: &DynamicObject,
    desired: &mut DynamicObject,
    version: &str,
) -> Result<Value> {
    resume_affinity::generation_patch(
        actual,
        desired,
        version,
        placement_node,
        |node, desired| {
            encode(&ClearedPlacement {
                node,
                successor: RequestIdentity::from_member(desired).map_err(rejected)?,
            })
            .map_err(rejected)
        },
        rejected,
    )
}

// formal: no decision — Project the retained node from the original typed placement decode.
fn placement_node(member: &DynamicObject) -> Result<Option<String>> {
    Ok(Placement::from_annotation(member)
        .map_err(rejected)?
        .map(Placement::into_node))
}
