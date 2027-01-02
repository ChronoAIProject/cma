verus! {

pub open spec fn access_reply_rule(ready: bool, result: AccessReply) -> bool {
    &&& ready ==> result is NoContent
    &&& !ready ==> result is SessionRequired
}

}
