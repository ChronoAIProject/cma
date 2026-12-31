//! Kubernetes resource quantity comparison for native warm-pool specs.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("quantity_spec.rs");

/// Only these fields may compare equal across Kubernetes quantity spellings.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quantity_field_rule(field, result)))]
pub fn quantity_field(field: Option<&str>) -> bool {
    match field {
        Some(field) => field == "cpu" || field == "memory" || field == "storage",
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures omitted_false_rule(field, result)))]
pub fn omitted_false_defaults(field: &str) -> bool {
    field == "hostNetwork"
        || field == "hostPID"
        || field == "hostIPC"
        || field == "shareProcessNamespace"
        || field == "privileged"
        || field == "readOnly"
}

// formal: blocked — Compare two parsed Kubernetes quantities with the existing relative tolerance. | Rust f64 arithmetic and string parsing | Parse both operands with parse_quantity and compare the computed nonnegative IEEE-754 values with agent_sandbox::pool::quantity::within_quantity_tolerance. | pool_quantity_comparison_preserves_the_original_tolerance
pub fn quantity_equal(found: &str, expected: &str) -> bool {
    let Some(found) = parse_quantity(found) else {
        return false;
    };
    let Some(expected) = parse_quantity(expected) else {
        return false;
    };
    let scale = found.abs().max(expected.abs()).max(1.0);
    within_quantity_tolerance(
        (found - expected).abs().to_bits(),
        (scale * 1e-12).to_bits(),
    )
}

// Infinity is the last ordered encoding in the nonnegative IEEE-754 half.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const POSITIVE_INFINITY: u64 = 0x7ff0_0000_0000_0000;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quantity_tolerance_rule(difference, tolerance, result)))]
pub fn within_quantity_tolerance(difference: u64, tolerance: u64) -> bool {
    difference <= POSITIVE_INFINITY && tolerance <= POSITIVE_INFINITY && difference <= tolerance
}

// formal: blocked — Parse the numeric prefix with Rust's f64 parser and scale it by its Kubernetes suffix. | str::parse and IEEE-754 division and multiplication | Use the exact split and scale from agent_sandbox::pool::quantity::quantity_prefix_end and agent_sandbox::pool::quantity::quantity_scale. | pool_quantity_comparison_preserves_the_original_tolerance
fn parse_quantity(value: &str) -> Option<f64> {
    let split = quantity_prefix_end(value.as_bytes());
    let (number, suffix) = value.split_at(split);
    let number = number.parse::<f64>().ok()?;
    let (numerator, denominator) = quantity_scale(suffix)?;
    Some(number * (numerator as f64 / denominator as f64))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quantity_prefix_rule(value@, result)))]
pub fn quantity_prefix_end(value: &[u8]) -> usize {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= value.len(),
            forall|index: int| 0 <= index < i ==> quantity_digit(#[trigger] value@[index]),
        decreases value.len() - i
    ))]
    while i < value.len() {
        let byte = value[i];
        if !byte.is_ascii_digit() && !matches!(byte, b'.' | b'+' | b'-') {
            return i;
        }
        i += 1;
    }
    i
}

/// Kubernetes decimal SI and binary SI suffix scales used by this comparison.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quantity_scale_rule(suffix, result)))]
pub fn quantity_scale(suffix: &str) -> Option<(u64, u64)> {
    if suffix == "" {
        Some((1, 1))
    } else if suffix == "n" {
        Some((1, 1_000_000_000))
    } else if suffix == "u" {
        Some((1, 1_000_000))
    } else if suffix == "m" {
        Some((1, 1_000))
    } else if suffix == "k" {
        Some((1_000, 1))
    } else if suffix == "M" {
        Some((1_000_000, 1))
    } else if suffix == "G" {
        Some((1_000_000_000, 1))
    } else if suffix == "T" {
        Some((1_000_000_000_000, 1))
    } else if suffix == "P" {
        Some((1_000_000_000_000_000, 1))
    } else if suffix == "E" {
        Some((1_000_000_000_000_000_000, 1))
    } else if suffix == "Ki" {
        Some((1_024, 1))
    } else if suffix == "Mi" {
        Some((1_048_576, 1))
    } else if suffix == "Gi" {
        Some((1_073_741_824, 1))
    } else if suffix == "Ti" {
        Some((1_099_511_627_776, 1))
    } else if suffix == "Pi" {
        Some((1_125_899_906_842_624, 1))
    } else if suffix == "Ei" {
        Some((1_152_921_504_606_846_976, 1))
    } else {
        None
    }
}
