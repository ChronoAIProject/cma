use cma_core_store::{
    agent_capacity_recovery::source_receipt::rules::recovery_source_head,
    agent_log_segments::writer_reconcile::rules::{ReceiptHead, ReceiptPosition},
};
use vstd::prelude::*;

verus! {
    fn captured_head_must_cover_the_original_position() {
        let receipt = ReceiptPosition { incarnation: "agent", revision: 12, last: 40, ordinal: 1, predecessor: None };
        let later = ReceiptPosition { incarnation: "agent", revision: 13, last: 41, ordinal: 2, predecessor: None };
        let accepted = recovery_source_head(&receipt, &later);
        assert(accepted matches ReceiptHead::Predecessor(ordinal) && ordinal == 0);
        let mismatched = ReceiptPosition { incarnation: "agent", revision: 12, last: 41, ordinal: 1, predecessor: None };
        let refused = recovery_source_head(&receipt, &mismatched);
        assert(refused is Invalid); // checks recovery_source_head_rule with capacity_source_receipt_client::captured_head_must_cover_the_original_position in capacity_source_receipt::captured_head_uses_the_receipt_predecessor
    }
}
