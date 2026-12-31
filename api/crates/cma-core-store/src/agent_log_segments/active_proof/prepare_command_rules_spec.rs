verus! {

pub open spec fn active_prepare_readback_rule<E>(outcome: &CommitResolution<E>, read: bool) -> bool {
    read <==> *outcome is Committed || *outcome is Unknown
}

}
