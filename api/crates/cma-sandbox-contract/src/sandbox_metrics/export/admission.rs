use super::{MAX_RESPONSE_BYTES, SOURCE_JOB};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("admission_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const LAST_EXPORT_SECOND: u64 = u64::MAX / 1_000;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_ROW_SAMPLES: usize = 300_000;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ExportScope<'a> {
    pub metric_name: &'a str,
    pub cluster: &'a str,
    pub namespace: &'a str,
    pub metrics_path: &'a str,
    pub is_volume: bool,
    pub names: &'a [String],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RowFields<'a> {
    pub metric_name: Option<&'a str>,
    pub cluster: Option<&'a str>,
    pub namespace: Option<&'a str>,
    pub job: Option<&'a str>,
    pub metrics_path: Option<&'a str>,
    pub container: Option<&'a str>,
    pub value_count: usize,
    pub timestamp_count: usize,
}

// Rule — Reject an oversized body or either overflowing endpoint, otherwise retain both endpoints in milliseconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures export_window_rule(length, from, to, result)))]
pub fn export_window(length: usize, from: u64, to: u64) -> Option<(u64, u64)> {
    if length > MAX_RESPONSE_BYTES || from > LAST_EXPORT_SECOND || to > LAST_EXPORT_SECOND {
        return None;
    }
    Some((from * 1_000, to * 1_000))
}

// Rule — Admit only rows with the exact selected source and matching arrays within the per-row sample cap.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures export_row_rule(scope, name, row, result)))]
pub fn admit_row<'a>(
    scope: &ExportScope<'_>,
    name: Option<&'a String>,
    row: RowFields<'_>,
) -> Option<&'a String> {
    let name = name?;
    let (Some(metric_name), Some(cluster), Some(namespace), Some(job), Some(metrics_path)) = (
        row.metric_name,
        row.cluster,
        row.namespace,
        row.job,
        row.metrics_path,
    ) else {
        return None;
    };
    if metric_name == scope.metric_name
        && cluster == scope.cluster
        && namespace == scope.namespace
        && job == SOURCE_JOB
        && metrics_path == scope.metrics_path
        && (scope.is_volume || matches!(row.container, Some(container) if container == "runtime"))
        && selected_identity(scope.names, name.as_str())
        && row.value_count == row.timestamp_count
        && row.value_count <= MAX_ROW_SAMPLES
    {
        Some(name)
    } else {
        None
    }
}

// Rule — Require an exact name anywhere in the selected name list.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == export_selected_identity(names@, name@)))]
pub fn selected_identity(names: &[String], name: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= names.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] names@[i])@ != name@,
        decreases names.len() - index
    ))]
    while index < names.len() {
        if names[index].as_str() == name {
            return true;
        }
        index += 1;
    }
    false
}
