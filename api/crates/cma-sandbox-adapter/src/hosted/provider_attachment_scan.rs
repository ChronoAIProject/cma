//! Scan the original ordered attachment and issuance observations.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_attachment_scan_spec.rs");

/// A missing order permits issuance. Every observed present order must allow it.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures attachment_orders_rule(orders@, allowed)))]
pub fn attachment_orders_allow_issue(orders: &[Option<bool>]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= orders@.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] orders@[i] != Some(false),
        decreases orders@.len() - index,
    ))]
    while index < orders.len() {
        if orders[index] == Some(false) {
            return false;
        }
        index += 1;
    }
    true
}

/// Return the first original candidate whose boot and operation both match.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures first_attachment_receipt_rule(rows@, boot, operation, found)))]
pub fn first_attachment_receipt(
    rows: &[Option<(&str, &str)>],
    boot: &str,
    operation: &str,
) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows@.len(),
            forall |i: int| 0 <= i < index ==> !attachment_receipt_matches(#[trigger] rows@[i], boot, operation),
        decreases rows@.len() - index,
    ))]
    while index < rows.len() {
        if let Some((candidate_boot, candidate_operation)) = rows[index] {
            if candidate_boot == boot && candidate_operation == operation {
                return Some(index);
            }
        }
        index += 1;
    }
    None
}

/// Accept exactly 32 lowercase ASCII hexadecimal bytes as a boot ID.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures attachment_boot_id_rule(bytes@, allowed)))]
pub fn attachment_boot_id_allowed(bytes: &[u8]) -> bool {
    bytes.len() == 32
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(accepted: bool => ensures accepted == attachment_boot_byte(*byte)))]
            |byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte),
        )
}
