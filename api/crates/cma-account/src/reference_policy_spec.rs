verus! {

pub open spec fn document_reference_edit_rule(reference: DocumentReference, selected: bool, result: DocumentReferenceEdit) -> bool {
    &&& (result == DocumentReferenceEdit::Keep <==> !selected)
    &&& (result == DocumentReferenceEdit::Remove <==> selected && !(reference is ReceiptComment))
    &&& (result == DocumentReferenceEdit::ClearTextAndReplaceAuthor <==> selected && reference is ReceiptComment)
}

pub open spec fn document_redaction_write_rule<T>(tombstone: Option<T>, revision: u64, result: DocumentRedactionWrite<T>) -> bool {
    match result {
        DocumentRedactionWrite::ReplaceAudit(audit) => tombstone == Some(audit),
        DocumentRedactionWrite::CompareAndReplaceLive { expected, next } => tombstone.is_none()
            && expected == revision && next as int == revision as int + 1,
        DocumentRedactionWrite::RevisionExhausted => tombstone.is_none() && revision == u64::MAX,
    }
}

}
