//! Classify scheduler text at the provider boundary before recording diagnostics.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("scheduling_spec.rs");

// formal: core — Read the scheduler summary up to preemption, normalize its clauses, and return each recognized class once in first-seen order. | scheduling::record_class
pub fn classes(message: &str) -> Vec<&'static str> {
    let mut reported = Vec::new();
    let summary = message
        .split_once(". preemption:")
        .map_or(message, |(summary, _)| summary);
    let reasons = summary
        .split_once(": ")
        .filter(|(prefix, _)| prefix.ends_with(" nodes are available"))
        .map_or(summary, |(_, reasons)| reasons);
    for clause in reasons.split(',').map(str::trim) {
        let reason = clause
            .split_once(' ')
            .filter(|(count, _)| count.bytes().all(|byte| byte.is_ascii_digit()))
            .map_or(clause, |(_, reason)| reason.trim_start());
        record_class(&mut reported, reason.trim_end_matches('.'));
    }
    reported
}

// Rule — Append exactly one fixed label for a recognized clause when it has not been seen, preserving the existing order.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures scheduler_class_step(old(reported)@, reason, final(reported)@)))]
pub fn record_class(reported: &mut Vec<&'static str>, reason: &str) {
    let Some(class) = classify(reason) else {
        return;
    };
    if reported.contains(&class) {
        return;
    }
    reported.push(class);
}

// Rule — Map an exact normalized reason or matching diagnostic edge pattern to its fixed label in priority order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == scheduler_reason_rule(reason)))]
pub fn classify(reason: &str) -> Option<&'static str> {
    let bytes = reason.as_bytes();
    if reason == "Insufficient cpu" {
        Some("cpu")
    } else if reason == "Insufficient memory" {
        Some("memory")
    } else if reason == "node(s) had volume node affinity conflict"
        || reason == "pod has unbound immediate PersistentVolumeClaims"
        || reason == "node(s) didn't find available persistent volumes to bind"
        || reason == "node(s) did not have enough free storage"
        || reason == "node(s) exceed max volume count"
        || (matches_edge(bytes, b"persistentvolumeclaim \"", Edge::Start)
            && (matches_edge(bytes, b"\" not found", Edge::End)
                || matches_edge(bytes, b"\" is being deleted", Edge::End)))
    {
        Some("volume")
    } else if reason == "node(s) didn't match Pod's node affinity/selector"
        || reason == "node(s) didn't match pod topology spread constraints"
        || reason == "node(s) didn't match pod affinity rules"
        || reason == "node(s) didn't match pod anti-affinity rules"
        || reason == "node(s) didn't satisfy existing pods anti-affinity rules"
        || reason == "node(s) were unschedulable"
        || reason == "node(s) didn't have free ports for the requested pod ports"
        || reason == "no nodes available to schedule pods"
        || matches_edge(bytes, b"node(s) had untolerated taint {", Edge::Start)
    {
        Some("placement")
    } else if matches_edge(bytes, b"exceeded quota: ", Edge::Start) {
        Some("quota")
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Edge {
    Start,
    End,
}

// Rule — Match every byte of the candidate at the selected edge when it fits.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == scheduler_edge_rule(text@, expected@, edge)))]
pub fn matches_edge(text: &[u8], expected: &[u8], edge: Edge) -> bool {
    if expected.len() > text.len() {
        return false;
    }
    let offset = match edge {
        Edge::Start => 0,
        Edge::End => text.len() - expected.len(),
    };
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            expected.len() <= text.len(),
            offset as int == scheduler_edge_offset(text@, expected@, edge),
            offset <= text.len() - expected.len(),
            index <= expected.len(),
            scheduler_edge_prefix(text@, expected@, offset as int, index as int),
        decreases expected.len() - index
    ))]
    for index in 0..expected.len() {
        if text[offset + index] != expected[index] {
            return false;
        }
    }
    true
}
