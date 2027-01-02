verus! {

pub open spec fn terminal_detached_home_result<D, H>(
    observed: TerminalDetachedHome<D, H>, step: TerminalDetachedStep<D, H>,
) -> bool {
    match observed {
        TerminalDetachedHome::Stored { row, expected } => {
            &&& (step is Ordinary <==> (row is None && expected is None))
            &&& (step is Decode <==> (row is Some && expected is Some))
            &&& (step matches TerminalDetachedStep::Decode { row: original, expected: authority } ==>
                row == Some(original) && expected == Some(authority))
            &&& (step is Conflict <==> ((row is Some) != (expected is Some)))
        },
        TerminalDetachedHome::Decoded { matches_expected, has_dispatch } => {
            &&& (step is CheckFailedHome <==> (matches_expected && !has_dispatch))
            &&& (step is Conflict <==> (!matches_expected || has_dispatch))
        },
        TerminalDetachedHome::FailedHome { released, has_native_pool } => {
            &&& (step is CheckReceipt <==> (!released && !has_native_pool))
            &&& (step is Conflict <==> (released || has_native_pool))
        },
    }
}

#[verifier::prophetic]
pub open spec fn terminal_home_ack_one_answer<'a, R, F: FnOnce(&'a R, &'a R) -> bool>(
    acknowledgement: TerminalHomeAck<'a, R>, same_receipt: F,
) -> bool {
    acknowledgement matches TerminalHomeAck::Accepted { retained: Some(receipt), observed } ==> {
        &&& same_receipt.requires((receipt, observed))
        &&& exists |answer: bool| #[trigger] same_receipt.ensures((receipt, observed), answer)
        &&& forall |one: bool, other: bool|
            #[trigger] same_receipt.ensures((receipt, observed), one)
                && #[trigger] same_receipt.ensures((receipt, observed), other) ==> one == other
    }
}

#[verifier::prophetic]
pub open spec fn terminal_home_ack_result<'a, R, F: FnOnce(&'a R, &'a R) -> bool>(
    acknowledgement: TerminalHomeAck<'a, R>, same_receipt: F, valid: bool,
) -> bool {
    match acknowledgement {
        TerminalHomeAck::Accepted { retained, observed } => {
            let exact = retained matches Some(receipt)
                && exists |answer: bool| #[trigger] same_receipt.ensures((receipt, observed), answer) && answer;
            valid == exact
        },
        TerminalHomeAck::Observe => valid,
        TerminalHomeAck::Other { has_retained_receipt } => valid == has_retained_receipt,
    }
}

pub open spec fn terminal_home_read_result<R>(
    kind: MajorOpKind, parent: Option<TerminalHomeParent<'_, R>>, pending: bool, step: TerminalHomeRead<'_, R>,
) -> bool {
    match parent {
        None => step is ConfirmAbsentDispatch,
        Some(home) => {
            let unbound = !home.released && !home.has_receipt && !home.has_native_pool;
            let replay = pending && kind is ProvisionSandbox;
            &&& (step is Confirmed <==> !unbound)
            &&& (step is ReadAcknowledgement <==> (unbound && replay))
            &&& (step is CheckDispatch <==> (unbound && !replay))
            &&& (step matches TerminalHomeRead::ReadAcknowledgement(request) ==> request == home.request)
            &&& (step matches TerminalHomeRead::CheckDispatch(request) ==> request == home.request)
        },
    }
}

pub open spec fn terminal_home_dispatch_result(
    pending: bool, stored: TerminalHomeDispatch, valid: bool,
) -> bool {
    if pending { valid == (stored is Exact) } else { valid == (stored is Absent) }
}

}
