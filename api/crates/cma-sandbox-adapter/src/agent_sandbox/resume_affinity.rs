//! Native resume affinity edits to the existing Kubernetes desired specification.
use super::resume_affinity_policy::{
    resume_affinity_annotation, resume_affinity_cleared_node, resume_affinity_complete,
    resume_affinity_count, resume_affinity_next_match, resume_affinity_patch_plan,
};
use kube::{api::DynamicObject, ResourceExt};
use serde_json::{json, Value};

const PREFERRED: &str = "preferredDuringSchedulingIgnoredDuringExecution";
const NODE_AFFINITY: &str = "/podTemplate/spec/affinity/nodeAffinity";

pub const CLEARED: &str = "cma/native-resume-placement-cleared";
pub const PAUSE_NODE: &str = "cma/native-resume-pause-node";
pub const PLACEMENT: &str = "cma/native-resume-placement";

// formal: blocked — Decode the original preferred node affinity field. | Serde Value and Kubernetes spec JSON | Missing means empty and a non-array returns the original refusal. | resume_affinity::native_resume_affinity_preserves_order_and_operator_terms
fn terms<'a, E>(spec: &'a Value, rejected: &impl Fn(&str) -> E) -> Result<&'a [Value], E> {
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

// formal: no decision — Borrow the original preferred node affinity field for editing.
fn preference_mut(spec: &mut Value) -> &mut Value {
    &mut spec["podTemplate"]["spec"]["affinity"]["nodeAffinity"][PREFERRED]
}

// formal: blocked — Append the exact term with the existing array encoding. | Serde Value | Retain every prior entry. | resume_affinity::native_resume_affinity_preserves_order_and_operator_terms
pub fn append_term<E>(
    desired: &mut DynamicObject,
    term: Value,
    rejected: impl Fn(&str) -> E,
) -> Result<(), E> {
    let mut preferred = terms(&desired.data["spec"], &rejected)?.to_vec();
    preferred.push(term);
    *preference_mut(&mut desired.data["spec"]) = json!(preferred);
    Ok(())
}

// formal: blocked — Count the actual equal node affinity terms. | Serde Value equality | Keep duplicates visible to the checked admission rule. | resume_affinity::native_resume_affinity_preserves_order_and_operator_terms
fn term_count(terms: &[Value], term: &Value) -> usize {
    terms.iter().filter(|entry| *entry == term).count()
}

// formal: no decision — Construct the original Kubernetes preference term for the supplied node.
pub fn prior_node_term(node: &str) -> Value {
    json!({
        "weight": 100,
        "preference": {"matchFields": [{"key": "metadata.name", "operator": "In", "values": [node]}]}
    })
}

// formal: blocked — Count the original terms and compare the actual retained placement term. | Serde Value equality | Supply the original matching-term count and ownership to the checked rule. | resume_affinity::native_resume_affinity_preserves_order_and_operator_terms
pub fn can_admit<E>(
    actual: &DynamicObject,
    term: &Value,
    previous: Option<Value>,
    rejected: impl Fn(&str) -> E,
) -> Result<bool, E> {
    let owned = previous.as_ref() == Some(term);
    // A matching operator-supplied term already expresses this preference.
    // Leave it under its original ownership.
    Ok(resume_affinity_count(
        term_count(terms(&actual.data["spec"], &rejected)?, term),
        owned,
    ))
}

// formal: blocked — Retain the original ordered preference comparison and lazy placement checks. | Kubernetes metadata and Serde Value equality | Accept additional terms only when all admitted terms appear in order. | resume_affinity::native_resume_affinity_preserves_order_and_operator_terms
pub fn verify_affinity<E, C>(
    actual: &DynamicObject,
    desired: &DynamicObject,
    admitted_spec: &mut Value,
    placement: impl FnOnce() -> Result<Option<String>, E>,
    cleared: impl FnOnce() -> Result<Option<C>, E>,
    cleared_node: impl FnOnce(C) -> Result<String, E>,
    rejected: impl Fn(&str) -> E,
) -> Result<(), E> {
    if !desired
        .annotations()
        .contains_key(super::pool::NATIVE_HOME_ANNOTATION)
    {
        return Ok(());
    }
    if !resume_affinity_annotation(
        actual.annotations().get(PLACEMENT).map(String::as_str),
        desired.annotations().get(PLACEMENT).map(String::as_str),
    ) {
        return Err(rejected(
            "native resume placement annotation differs from admission",
        ));
    }
    let placement = placement()?;
    let cleared = resume_affinity_cleared_node(placement.as_ref(), cleared()?).map_err(|()| {
        rejected("cleared native resume placement differs from successor authority")
    })?;
    if let Some(cleared) = cleared {
        let node = cleared_node(cleared)?;
        if !resume_affinity_count(
            term_count(
                terms(&actual.data["spec"], &rejected)?,
                &prior_node_term(&node),
            ),
            false,
        ) {
            return Err(rejected(
                "cleared native resume preference is still present",
            ));
        }
    }
    if let Some(placement) = placement {
        let existing = terms(&actual.data["spec"], &rejected)?;
        if !resume_affinity_count(term_count(existing, &prior_node_term(&placement)), true) {
            return Err(rejected("native resume preference differs from admission"));
        }
        let admitted = terms(admitted_spec, &rejected)?;
        let mismatch = || rejected("native preferred node affinity differs from admission");
        let mut cursor = 0;
        let mut matched = 0;
        for term in admitted {
            let found = existing
                .iter()
                .enumerate()
                .skip(cursor)
                .find_map(|(index, value)| (value == term).then_some(index));
            cursor =
                resume_affinity_next_match(cursor, found, existing.len()).ok_or_else(&mismatch)?;
            matched += 1;
        }
        if !resume_affinity_complete(matched, admitted.len()) {
            return Err(mismatch());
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

// formal: blocked — Remove only the previous owned term before considering the new term. | Kubernetes merge patch and Serde Value equality | Reject duplicate terms and retain the original cleared successor and annotation updates. | resume_affinity::native_resume_affinity_preserves_order_and_operator_terms
pub fn generation_patch<E>(
    actual: &DynamicObject,
    desired: &mut DynamicObject,
    version: &str,
    placement: impl Fn(&DynamicObject) -> Result<Option<String>, E>,
    encode_cleared: impl FnOnce(String, &DynamicObject) -> Result<String, E>,
    rejected: impl Fn(&str) -> E,
) -> Result<Value, E> {
    let mut patch = json!({
        "metadata": {"uid": actual.uid(), "resourceVersion": version, "annotations": desired.annotations()},
        "spec": desired.data["spec"],
    });
    for annotation in [PAUSE_NODE, CLEARED] {
        if actual.annotations().contains_key(annotation) {
            patch["metadata"]["annotations"][annotation] = Value::Null;
        }
    }
    let previous = placement(actual)?;
    let next = placement(desired)?;
    let Some(plan) = resume_affinity_patch_plan(previous, next) else {
        return Ok(patch);
    };

    let mut preferred = terms(&actual.data["spec"], &rejected)?.to_vec();
    if let Some(previous) = plan.previous {
        let term = prior_node_term(&previous);
        if !resume_affinity_count(term_count(&preferred, &term), true) {
            return Err(rejected(
                "previous native resume preference differs from admission",
            ));
        }
        preferred.retain(|entry| *entry != term);
        if plan.clear {
            patch["metadata"]["annotations"][PLACEMENT] = Value::Null;
            let encoded = encode_cleared(previous, desired)?;
            patch["metadata"]["annotations"][CLEARED] = json!(&encoded);
            desired.annotations_mut().insert(CLEARED.into(), encoded);
        }
    }
    if let Some(next) = plan.next {
        let term = prior_node_term(&next);
        if !resume_affinity_count(term_count(&preferred, &term), false) {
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
