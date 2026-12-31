use crate::retry::native_pool_write_uri_rule;

verus! {

pub open spec fn native_retry_clone_rule(marked: bool, method: &str, path: &str, clone: bool) -> bool {
    clone == (!marked && !native_pool_write_uri_rule(method, path))
}

}
