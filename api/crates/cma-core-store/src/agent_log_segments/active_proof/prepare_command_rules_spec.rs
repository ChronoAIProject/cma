verus! {

pub open spec fn active_prepare_readback_rule(disposition: CommitDisposition, read: bool) -> bool {
    read <==> !(disposition is Refused)
}

}
