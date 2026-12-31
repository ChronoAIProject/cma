use crate::agent_log_segments::writer_reconcile::rules::{
    optional_digest_matches, ReceiptHead, ReceiptPosition,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Decide the source read after the carrier already established Agent revision custody.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures recovery_source_head_rule(receipt, head, plan)))]
pub fn recovery_source_head(
    receipt: &ReceiptPosition<'_>,
    head: &ReceiptPosition<'_>,
) -> ReceiptHead {
    if head.incarnation != receipt.incarnation
        || head.last < receipt.last
        || head.revision < receipt.revision
        || head.ordinal < receipt.ordinal
        || (head.revision == receipt.revision && head.last != receipt.last)
        || (head.ordinal == receipt.ordinal
            && !optional_digest_matches(&head.predecessor, &receipt.predecessor))
    {
        return ReceiptHead::Invalid;
    }
    if receipt.ordinal > 0 {
        ReceiptHead::Predecessor(receipt.ordinal - 1)
    } else {
        ReceiptHead::Current
    }
}
