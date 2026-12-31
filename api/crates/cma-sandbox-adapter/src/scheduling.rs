//! Classify scheduler text at the provider boundary before recording diagnostics.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("scheduling_spec.rs");

mod parse;
use parse::{normalized_clause, read_chars, summary_spans};

// Kubernetes TaintToleration.Filter emits the braced prefix in https://github.com/kubernetes/kubernetes/blob/v1.34.0/pkg/scheduler/framework/plugins/tainttoleration/taint_toleration.go#L119-L120 and the exact plural reason in https://github.com/kubernetes/kubernetes/blob/v1.37.3/pkg/scheduler/framework/plugins/tainttoleration/taint_toleration.go#L132-L133.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const LEGACY_TAINT_PREFIX: &[u8; 31] = b"node(s) had untolerated taint {";
#[cfg_attr(verus_keep_ghost, verus_verify)]
const CURRENT_TAINT_REASON: &str = "node(s) had untolerated taint(s)";

// Rule — Parse the scheduler message and emit each recognized label once in first-seen order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scheduler_message_rule(message@, result@)))]
pub fn classes(message: &str) -> Vec<&'static str> {
    let chars = read_chars(message);
    let summary = summary_spans(&chars);
    labels_from_spans(&chars, &summary)
}

// Rule — Process the complete scheduler summary and return its exact labels.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires scheduler_spans_rule(chars@, summary._preemption, summary._colon, summary.clauses@),
        span_bounds(chars@, summary.clauses@),
    ensures scheduler_full_labels_rule(chars@, result@),
))]
pub fn labels_from_spans(chars: &[char], summary: &parse::SummarySpans) -> Vec<&'static str> {
    collect_labels(chars, &summary.clauses)
}

// Rule — Process validated clauses in order and emit each recognized label once.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forall |i: int| 0 <= i < spans.len() ==> {
        let span = #[trigger] spans@[i];
        span.0 <= span.1 <= chars.len()
    },
    ensures scheduler_fold_rule(chars@, spans@, result@),
))]
pub fn collect_labels(chars: &[char], spans: &[(usize, usize)]) -> Vec<&'static str> {
    let mut reported = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= spans.len(),
            forall |i: int| 0 <= i < spans.len() ==> {
                let span = #[trigger] spans@[i];
                span.0 <= span.1 <= chars.len()
            },
            reported@ =~= labels_prefix(chars@, spans@, index as nat),
        decreases spans.len() - index
    ))]
    while index < spans.len() {
        let (start, end) = spans[index];
        let reason = normalized_clause(chars.get(start..end).unwrap());
        record_class(&mut reported, reason.as_str());
        index += 1;
    }
    reported
}

// Rule — Append exactly one fixed label for a recognized clause when it has not been seen, preserving the existing order.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures scheduler_class_step(old(reported)@, reason, final(reported)@), final(reported)@ == label_step(old(reported)@, reason@)))]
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
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scheduler_reason_rule(reason, result)))]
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
        || matches_untolerated_taint(reason)
    {
        Some("placement")
    } else if matches_edge(bytes, b"exceeded quota: ", Edge::Start) {
        Some("quota")
    } else {
        None
    }
}

// Rule — Match the legacy braced taint reason or the exact current scheduler reason.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scheduler_taint_reason_rule(reason@, result)))]
pub fn matches_untolerated_taint(reason: &str) -> bool {
    reason == CURRENT_TAINT_REASON
        || matches_edge(reason.as_bytes(), LEGACY_TAINT_PREFIX, Edge::Start)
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
