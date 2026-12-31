verus! {
pub open spec fn first_ready_completion_rule(ready: Option<&str>, result: bool) -> bool {
    result <==> ready is None
}
}
