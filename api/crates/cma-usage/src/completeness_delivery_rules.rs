//! Receipt custody and claim identity for the completeness outbox.

use crate::{allocated_transport_rules::allocated_wire_id, usage_outbox_rules::outbox_decimal};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("completeness_delivery_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CompletenessReceiptFields<'a> {
    pub statement: &'a str,
    pub receipt: &'a str,
    pub digest: &'a str,
    pub accepted_at: &'a str,
    pub custody: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures completeness_receipt_custody_rule(
    receipt, statement, digest, result,
)))]
pub fn completeness_receipt_custody(
    receipt: &CompletenessReceiptFields<'_>,
    statement: &str,
    digest: &str,
) -> bool {
    receipt.statement == statement
        && receipt.digest == digest
        && receipt.custody == "persisted"
        && allocated_wire_id(receipt.receipt)
        && matches!(outbox_decimal(receipt.accepted_at), Some(accepted) if accepted > 0)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CompletenessDeliveryPage<'a> {
    pub namespace: &'a str,
    pub after: &'a str,
    pub separator: &'static str,
    pub upper_suffix: &'static str,
    pub limit: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures completeness_delivery_page_rule(
    enabled, namespace, after, result,
)))]
pub fn completeness_delivery_page<'a>(
    enabled: bool,
    namespace: &'a str,
    after: &'a str,
) -> Option<CompletenessDeliveryPage<'a>> {
    if !enabled {
        return None;
    }
    Some(CompletenessDeliveryPage {
        namespace,
        after,
        separator: "/",
        upper_suffix: "0",
        limit: 32,
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures completeness_scoped_id_rule(
    stored, prefix, statement, result,
)))]
pub fn completeness_scoped_id(stored: &str, prefix: &str, statement: &str) -> bool {
    if !allocated_wire_id(statement) {
        return false;
    }
    let stored_bytes = stored.as_bytes();
    let prefix_bytes = prefix.as_bytes();
    let statement_bytes = statement.as_bytes();
    if stored_bytes.len().checked_sub(prefix_bytes.len()) != Some(statement_bytes.len()) {
        return false;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost qualified = prefix.spec_bytes() + statement.spec_bytes(); }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= stored_bytes.len(), prefix_bytes.len() <= stored_bytes.len(),
            stored_bytes.len() == prefix_bytes.len() + statement_bytes.len(),
            stored_bytes@ == stored.spec_bytes(), prefix_bytes@ == prefix.spec_bytes(),
            statement_bytes@ == statement.spec_bytes(), qualified == prefix_bytes@ + statement_bytes@,
            forall |i: int| 0 <= i < index ==> #[trigger] stored_bytes@[i] == qualified[i],
        decreases stored_bytes.len() - index,
    ))]
    while index < stored_bytes.len() {
        let byte = if index < prefix_bytes.len() {
            prefix_bytes[index]
        } else {
            statement_bytes[index - prefix_bytes.len()]
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(byte == qualified[index as int]); }
        if stored_bytes[index] != byte {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(stored.spec_bytes() != qualified) by {
                    if stored.spec_bytes() == qualified {
                        assert(stored_bytes@[index as int] == qualified[index as int]);
                    }
                }
                assert(completeness_scoped_id_rule(stored, prefix, statement, false));
            }
            return false;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(stored.spec_bytes() =~= qualified); }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const COMPLETENESS_LEASE_MS: u32 = 120_000;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures completeness_deadline_rule(now, delay, result)))]
pub fn completeness_deadline(now: i64, delay: u32) -> Option<i64> {
    now.checked_add(i64::from(delay))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CompletenessDeliveryOutcome<R> {
    Accepted(R),
    Retry(u64),
    WaitForPredecessor(u64),
    Hold,
    HoldStream,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CompletenessFinish<R> {
    Accept(R),
    DueAfter { delay: u32, release: bool },
    Hold,
    HoldStream,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures completeness_delivery_finish_rule(outcome, result)))]
pub fn completeness_delivery_finish<R>(
    outcome: CompletenessDeliveryOutcome<R>,
) -> CompletenessFinish<R> {
    match outcome {
        CompletenessDeliveryOutcome::Accepted(receipt) => CompletenessFinish::Accept(receipt),
        CompletenessDeliveryOutcome::Retry(seconds)
        | CompletenessDeliveryOutcome::WaitForPredecessor(seconds) => CompletenessFinish::DueAfter {
            delay: (seconds.clamp(1, 3600) * 1000) as u32,
            release: matches!(outcome, CompletenessDeliveryOutcome::WaitForPredecessor(_)),
        },
        CompletenessDeliveryOutcome::Hold => CompletenessFinish::Hold,
        CompletenessDeliveryOutcome::HoldStream => CompletenessFinish::HoldStream,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures completeness_next_generation_rule(stored, result)
))]
pub fn completeness_next_generation(stored: Option<i64>) -> Option<i64> {
    match stored {
        Some(previous) => previous.checked_add(1),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures completeness_stream_restriction_rule(stored, result)
))]
pub fn completeness_stream_restriction(stored: Option<Option<bool>>) -> Option<bool> {
    stored.unwrap_or(Some(false))
}
