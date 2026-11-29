use super::{
    decode, encode, rejected, valid_node, Placement, RequestIdentity, Result, PAUSE_NODE, PLACEMENT,
};
use kube::{api::DynamicObject, ResourceExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const CLEARED: &str = "cma/native-resume-placement-cleared";
const PREFERRED: &str = "preferredDuringSchedulingIgnoredDuringExecution";
const NODE_AFFINITY: &str = "/podTemplate/spec/affinity/nodeAffinity";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ClearedPlacement {
    node: String,
    successor: RequestIdentity,
}

fn terms(spec: &Value) -> Result<&[Value]> {
    match spec
        .pointer(NODE_AFFINITY)
        .and_then(|affinity| affinity.get(PREFERRED))
    {
        Some(value) => value
            .as_array()
            .map(Vec::as_slice)
            .ok_or_else(|| rejected("invalid native preferred node affinity")),
        None => Ok(&[]),
    }
}

fn preference_mut(spec: &mut Value) -> &mut Value {
    &mut spec["podTemplate"]["spec"]["affinity"]["nodeAffinity"][PREFERRED]
}

pub(super) fn append_term(desired: &mut DynamicObject, term: Value) -> Result<()> {
    let mut preferred = terms(&desired.data["spec"])?.to_vec();
    preferred.push(term);
    *preference_mut(&mut desired.data["spec"]) = json!(preferred);
    Ok(())
}

fn term_count(terms: &[Value], term: &Value) -> usize {
    terms.iter().filter(|entry| *entry == term).count()
}

pub(super) fn can_admit(actual: &DynamicObject, placement: &Placement) -> Result<bool> {
    let term = placement.term();
    let previous = decode::<Placement>(actual, PLACEMENT)?;
    let owned = previous.is_some_and(|previous| previous.term() == term);
    // A matching operator-supplied term already expresses this preference.
    // Leave it under its original ownership.
    Ok(term_count(terms(&actual.data["spec"])?, &term) == usize::from(owned))
}

pub(in crate::agent_sandbox) fn verify_affinity(
    actual: &DynamicObject,
    desired: &DynamicObject,
    admitted_spec: &mut Value,
) -> Result<()> {
    if !desired
        .annotations()
        .contains_key(super::super::NATIVE_HOME_ANNOTATION)
    {
        return Ok(());
    }
    if actual.annotations().get(PLACEMENT) != desired.annotations().get(PLACEMENT) {
        return Err(rejected(
            "native resume placement annotation differs from admission",
        ));
    }
    let placement = decode::<Placement>(desired, PLACEMENT)?;
    let cleared = decode::<ClearedPlacement>(actual, CLEARED)?;
    if let Some(cleared) = cleared {
        if placement.is_some()
            || !valid_node(&cleared.node)
            || !cleared.successor.matches_member(actual)
            || !cleared.successor.matches_member(desired)
        {
            return Err(rejected(
                "cleared native resume placement differs from successor authority",
            ));
        }
        if term_count(
            terms(&actual.data["spec"])?,
            &super::prior_node_term(&cleared.node),
        ) != 0
        {
            return Err(rejected(
                "cleared native resume preference is still present",
            ));
        }
    }
    if let Some(placement) = placement {
        let existing = terms(&actual.data["spec"])?;
        if term_count(existing, &placement.term()) != 1 {
            return Err(rejected("native resume preference differs from admission"));
        }
        let mut live = existing.iter();
        for term in terms(admitted_spec)? {
            if !live.any(|value| value == term) {
                return Err(rejected(
                    "native preferred node affinity differs from admission",
                ));
            }
        }
        // The controller may supply additional terms. The checked ordered
        // subset above replaces array equality for this field only.
        if let Some(affinity) = admitted_spec
            .pointer_mut(NODE_AFFINITY)
            .and_then(Value::as_object_mut)
        {
            affinity.remove(PREFERRED);
        }
    }
    Ok(())
}

pub(in crate::agent_sandbox) fn generation_patch(
    actual: &DynamicObject,
    desired: &mut DynamicObject,
    version: &str,
) -> Result<Value> {
    let mut patch = json!({
        "metadata": {"uid": actual.uid(), "resourceVersion": version, "annotations": desired.annotations()},
        "spec": desired.data["spec"],
    });
    for annotation in [PAUSE_NODE, CLEARED] {
        if actual.annotations().contains_key(annotation) {
            patch["metadata"]["annotations"][annotation] = Value::Null;
        }
    }
    let previous = decode::<Placement>(actual, PLACEMENT)?;
    let next = decode::<Placement>(desired, PLACEMENT)?;
    if previous.is_none() && next.is_none() {
        return Ok(patch);
    }

    let mut preferred = terms(&actual.data["spec"])?.to_vec();
    if let Some(previous) = previous {
        let term = previous.term();
        if term_count(&preferred, &term) != 1 {
            return Err(rejected(
                "previous native resume preference differs from admission",
            ));
        }
        preferred.retain(|entry| *entry != term);
        if next.is_none() {
            patch["metadata"]["annotations"][PLACEMENT] = Value::Null;
            let cleared = ClearedPlacement {
                node: previous.prior.node,
                successor: RequestIdentity::from_member(desired)?,
            };
            let encoded = encode(&cleared)?;
            patch["metadata"]["annotations"][CLEARED] = json!(&encoded);
            desired.annotations_mut().insert(CLEARED.into(), encoded);
        }
    }
    if let Some(next) = next {
        let term = next.term();
        if preferred.contains(&term) {
            return Err(rejected(
                "native resume preference already belongs to the provider",
            ));
        }
        preferred.push(term);
    }
    let spec = &mut patch["spec"];
    *preference_mut(spec) = if preferred.is_empty() {
        Value::Null
    } else {
        json!(preferred)
    };
    Ok(patch)
}
