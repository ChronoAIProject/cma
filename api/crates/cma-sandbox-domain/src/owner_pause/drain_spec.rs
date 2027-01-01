verus! {
pub open spec fn credit_drain_completion_rule<R>(
    replies: Seq<Option<R>>,
    result: Option<Vec<R>>,
) -> bool {
    match result {
        Some(receipts) => receipts@.len() == replies.len()
            && (forall |i: int| 0 <= i < replies.len() ==>
                (#[trigger] replies[i]) == Some(receipts@[i])),
        None => exists |i: int| 0 <= i < replies.len() && (#[trigger] replies[i]) is None,
    }
}
}
