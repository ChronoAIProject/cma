use crate::agent_log_segments::writer_reconcile::rules::optional_receipt_digest_rule;

verus! {

pub open spec fn recovery_source_head_rule(
    receipt: &ReceiptPosition, head: &ReceiptPosition, plan: ReceiptHead,
) -> bool {
    let covers = head.incarnation@ == receipt.incarnation@
        && head.last >= receipt.last && head.revision >= receipt.revision && head.ordinal >= receipt.ordinal
        && (head.revision == receipt.revision ==> head.last == receipt.last)
        && (head.ordinal == receipt.ordinal ==> optional_receipt_digest_rule(&head.predecessor, &receipt.predecessor, true));
    match plan {
        ReceiptHead::Invalid => !covers,
        ReceiptHead::Current => covers && receipt.ordinal <= 0,
        ReceiptHead::Predecessor(ordinal) => covers && receipt.ordinal > 0 && ordinal as int + 1 == receipt.ordinal as int,
    }
}

}
