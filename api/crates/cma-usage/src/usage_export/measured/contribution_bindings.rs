use super::input::MeasuredInput;
use crate::{
    completeness_contract::Number,
    sandbox_metrics::{BindingKind, Range},
    usage_export::measured_completeness_rules::{
        measured_contribution_binding, measured_contribution_support,
    },
};

// formal: blocked — Binding contains floating point, and Vec sorting and deduplication order the revisions. measured_contribution_binding proves the authority of each selected revision. | measured_usage::measured_contribution_bindings_preserve_scope_and_support
pub fn contribution_binding_revisions(
    input: &MeasuredInput,
    kind: BindingKind,
    sandbox: &str,
    owner: &str,
) -> Vec<Number> {
    let mut revisions = input
        .bindings
        .iter()
        .filter(|binding| {
            measured_contribution_binding(
                binding.kind,
                kind,
                (&binding.sandbox_id, &binding.owner_subject),
                (sandbox, owner),
            )
        })
        .map(|binding| Number(binding.revision))
        .collect::<Vec<_>>();
    revisions.sort_unstable();
    revisions.dedup();
    revisions
}

// formal: blocked — Binding carries floating point, and bridge expansion formats segment identities. measured_contribution_binding and measured_contribution_support prove scope and interval selection. | measured_usage::measured_contribution_bindings_preserve_scope_and_support
pub fn contribution_binding_ranges(
    input: &MeasuredInput,
    kind: BindingKind,
    sandbox: &str,
    owner: &str,
    bucket: Range,
) -> Vec<Range> {
    input
        .binding_segments()
        .into_iter()
        .filter(|(_, binding)| {
            measured_contribution_binding(
                binding.kind,
                kind,
                (&binding.sandbox_id, &binding.owner_subject),
                (sandbox, owner),
            )
        })
        .filter_map(|(_, binding)| {
            measured_contribution_support(binding.proof_status, binding.range(bucket.to), bucket)
        })
        .collect()
}
