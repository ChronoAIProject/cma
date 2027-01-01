verus! {

pub open spec fn erasure_selector_destructive_rule(rule: Erasure, delete: bool) -> bool {
    delete == match rule {
        Erasure::Owner(_) | Erasure::Linked(..) | Erasure::LinkedKey(..) | Erasure::OwnerKey(_) => true,
        Erasure::Reference(reference) => reference is ActivityTargets || reference is DiagnosticBindings,
        _ => false,
    }
}

pub open spec fn erasure_receipt_author_read_rule(read: ReceiptAuthorRead) -> bool {
    read.receipts@[0]@ == "record.receipts"@
    && read.receipts@[1]@ == "audit.receipts"@
    && read.author@ == "outcome.comment.author_subject"@
}

pub open spec fn erasure_receipt_author_match_rule(authors: Seq<&str>, subject: &str, found: bool) -> bool {
    found == (exists |i: int| 0 <= i < authors.len() && #[trigger] authors[i]@ == subject@)
}

}
