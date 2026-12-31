use super::{decode, encode, rejected, valid_node, Placement, RequestIdentity, Result, PLACEMENT};
use cma_sandbox_adapter::resume_affinity::{self, CLEARED};
use kube::api::DynamicObject;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ClearedPlacement {
    node: String,
    successor: RequestIdentity,
}

// formal: core — Pass the original typed term to the native affinity editor. | cma_sandbox_adapter::resume_affinity::append_term
pub(super) fn append_term(desired: &mut DynamicObject, term: Value) -> Result<()> {
    resume_affinity::append_term(desired, term, rejected)
}

// formal: core — Forward the actual admitted and retained placement terms in the same read order. | cma_sandbox_adapter::resume_affinity::can_admit
pub(super) fn can_admit(actual: &DynamicObject, placement: &Placement) -> Result<bool> {
    let term = placement.term();
    let previous = decode::<Placement>(actual, PLACEMENT)?.map(|placement| placement.term());
    resume_affinity::can_admit(actual, &term, previous, rejected)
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
        || decode::<ClearedPlacement>(actual, CLEARED),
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
                successor: RequestIdentity::from_member(desired)?,
            })
        },
        rejected,
    )
}

// formal: no decision — Project the retained node from the original typed placement decode.
fn placement_node(member: &DynamicObject) -> Result<Option<String>> {
    Ok(decode::<Placement>(member, PLACEMENT)?.map(|placement| placement.prior.node))
}
