use cma_sandbox_adapter::native_http_exchange::*;
use vstd::prelude::*;

verus! {

pub fn checks_status_and_refusal_bounds() {
    let success = native_reply_read(299, true, 8192, 4096);
    let redirect = native_reply_read(300, false, 8192, 4096);
    let desktop = native_reply_read(503, false, 8192, 4096);
    let mutation = native_reply_read(503, true, 8192, 4096);
    let stricter_request = native_reply_read(400, true, 1024, 4096);
    assert(success == NativeReplyRead::Body(8192) && redirect == NativeReplyRead::Discard // checks native_reply_read_rule with native_http_exchange_checks::checks_status_and_refusal_bounds in native_http_exchange::native_reply_bounds_each_route
        && desktop == NativeReplyRead::DesktopRefusal && mutation == NativeReplyRead::Body(4096)
        && stricter_request == NativeReplyRead::Body(1024));
}

}
