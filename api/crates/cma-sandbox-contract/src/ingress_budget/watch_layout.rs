//! Fixed backing allowance for Tokio watch handles.

use super::failure::AdmissionRefusal;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("watch_layout_spec.rs");

/// Layout observations from Tokio, the platform lock and the actual custody type.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WatchLayout {
    pub value_size: usize,
    pub value_align: usize,
    pub notify_size: usize,
    pub notify_align: usize,
    pub word_size: usize,
    pub word_align: usize,
    pub lock_backing: usize,
    pub reservation_size: usize,
    pub reservation_align: usize,
}

// Rule — Charge each observed watch layout term and reject the platform before checking size.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    ingress_watch_layout_rule(supported, layout, result)
))]
pub fn watch_backing_bytes(
    supported: bool,
    layout: WatchLayout,
) -> Result<usize, AdmissionRefusal> {
    if !supported {
        return Err(AdmissionRefusal::InvalidPlan {
            phase: "unsupported watch platform layout",
        });
    }
    let invalid = AdmissionRefusal::InvalidPlan {
        phase: "watch backing storage",
    };
    if layout.value_align == 0 || layout.notify_align == 0 || layout.word_align == 0 {
        return Err(invalid);
    }

    let value = layout.value_size as u128 + layout.value_align as u128 - 1;
    let notifies = 9 * (layout.notify_size as u128 + layout.notify_align as u128 - 1);
    let counters = 6 * (layout.word_size as u128 + layout.word_align as u128 - 1);
    let padding = layout.value_align as u128 + layout.notify_align as u128;
    let custody = layout.reservation_size as u128
        + 2 * layout.word_size as u128
        + layout.reservation_align as u128;
    let bytes = value + notifies + counters + padding + layout.lock_backing as u128 + custody;
    if bytes > u32::MAX as u128 {
        return Err(invalid);
    }
    Ok(bytes as usize)
}
