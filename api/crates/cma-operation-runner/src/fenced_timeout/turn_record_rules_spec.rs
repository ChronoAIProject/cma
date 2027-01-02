verus! {

pub open spec fn receipt_coordinates<R>(original: &ReceiptReadback<R>, observed: &ReceiptReadback<R>) -> bool {
    original.admitted@ == observed.admitted@ && original.order == observed.order
        && original.cursor == observed.cursor
}

pub open spec fn command_coordinates<C>(original: &CommandReadback<C>, observed: &CommandReadback<C>) -> bool {
    original.key@ == observed.key@ && original.revision == observed.revision
        && original.target == observed.target
}

#[verifier::prophetic]
pub open spec fn record_equality<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    original: &'a T, observed: &'a T, equal: F,
) -> bool {
    &&& equal.requires((original, observed))
    &&& equal.ensures((original, observed), *original == *observed)
    &&& forall|answer: bool| #[trigger] equal.ensures((original, observed), answer)
        ==> answer == (*original == *observed)
}

#[verifier::prophetic]
pub open spec fn receipt_readback_answers<'a, R, F: Fn(&'a R, &'a R) -> bool>(
    original: &ReceiptReadback<'a, R>, observed: &ReceiptReadback<'a, R>, equal: F,
) -> bool {
    record_equality(original.record, observed.record, equal)
}

#[verifier::prophetic]
pub open spec fn command_readback_answers<'a, C, F: Fn(&'a C, &'a C) -> bool>(
    original: &CommandReadback<'a, C>, observed: &CommandReadback<'a, C>, equal: F,
) -> bool {
    record_equality(original.record, observed.record, equal)
}

#[verifier::prophetic]
pub open spec fn receipt_readback_rule<'a, R, F: Fn(&'a R, &'a R) -> bool>(
    original: &ReceiptReadback<'a, R>, observed: &ReceiptReadback<'a, R>, equal: F, same: bool,
) -> bool {
    if receipt_coordinates(original, observed) {
        equal.ensures((original.record, observed.record), same) && same == (*original.record == *observed.record)
    } else {
        !same
    }
}

#[verifier::prophetic]
pub open spec fn command_readback_rule<'a, C, F: Fn(&'a C, &'a C) -> bool>(
    original: &CommandReadback<'a, C>, observed: &CommandReadback<'a, C>, equal: F, same: bool,
) -> bool {
    if command_coordinates(original, observed) {
        equal.ensures((original.record, observed.record), same) && same == (*original.record == *observed.record)
    } else {
        !same
    }
}

}
