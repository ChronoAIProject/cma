use crate::sandbox_metrics::{MetricsError, Result};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("controlled_report_update_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ControlledWrite<'a> {
    Apply { collection: &'a str },
    Fence { key: &'a str, holder: &'a str },
}

/// Plan one rollup batch under the original worker's lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    controlled_report_update_rule(count, key, holder, collection, result)
))]
pub fn controlled_report_update<'a>(
    count: usize,
    key: &'a str,
    holder: &'a str,
    collection: &'a str,
) -> Result<[ControlledWrite<'a>; 2]> {
    if count > 200 {
        return Err(MetricsError::Busy);
    }
    Ok([
        ControlledWrite::Apply { collection },
        ControlledWrite::Fence { key, holder },
    ])
}

/// Select the next nonempty range and advance the cursor by exactly that range.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    next_rollup_batch_rule(len, *old(offset), *final(offset), result),
))]
pub fn next_rollup_batch(len: usize, offset: &mut usize) -> Option<(usize, usize)> {
    let first = *offset;
    if first >= len {
        return None;
    }
    let end = first.saturating_add(200).min(len);
    *offset = end;
    Some((first, end))
}
