verus! {

pub closed spec fn stored_startup_evidence(
    receipt: &OriginalOpenReceipt,
) -> Option<(Seq<char>, u64, Seq<char>)> {
    match &receipt.startup {
        Some(startup) => Some((
            startup.operation_id@,
            startup.originating_fence,
            startup.conversation_id@,
        )),
        None => None,
    }
}

pub open spec fn original_open_startup_rule(
    receipt: &OriginalOpenReceipt,
    observed: Option<(&str, u64, &str)>,
) -> bool {
    stored_startup_evidence(receipt) == match observed {
        Some((operation, fence, conversation)) => Some((operation@, fence, conversation@)),
        None => None,
    }
}

} // verus!
