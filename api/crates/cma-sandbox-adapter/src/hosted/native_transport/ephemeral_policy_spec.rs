verus! {

pub open spec fn native_reply_read_rule(
    status: u16, mutation: bool, limit: usize, refusal_limit: usize, plan: NativeReplyRead,
) -> bool {
    match plan {
        NativeReplyRead::Body(bytes) => if 199 < status < 300 {
            bytes == limit
        } else {
            mutation && bytes <= limit && bytes <= refusal_limit
                && (bytes == limit || bytes == refusal_limit)
        },
        NativeReplyRead::DesktopRefusal => status == 503 && !mutation,
        NativeReplyRead::Discard => !(199 < status < 300) && status != 503 && !mutation,
    }
}

}
