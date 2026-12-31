use cma_sandbox_adapter::native_connection_retry::permits_retry_clone;
use vstd::prelude::*;

verus! {

pub fn check_native_retry_clone(marked: bool, method: &str, path: &str) {
    let retry = permits_retry_clone(marked, method, path);
    assert(marked ==> !retry);
    let marked_read = permits_retry_clone(true, "GET", "/");
    let unmarked_read = permits_retry_clone(false, "GET", "/");
    proof {
        reveal_strlit("GET");
        reveal_strlit("POST");
        reveal_strlit("PUT");
        reveal_strlit("PATCH");
        reveal_strlit("DELETE");
    }
    assert(!marked_read && unmarked_read); // checks native_retry_clone_rule with native_connection_retry::check_native_retry_clone in native_clone_admission_preserves_the_marked_and_write_boundaries
}

}
